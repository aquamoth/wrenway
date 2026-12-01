# Serving several VLANs from the Debian HAL

Research for [issue #114](https://github.com/aquamoth/wrenway/issues/114). The question: how does a Debian 13 box with systemd-networkd, nftables, dnsmasq, Unbound and tc serve several VLANs, and what do switches and access points need from it?

It builds on earlier research, cited by issue:

- [#23, switch ports that follow the device](https://github.com/aquamoth/wrenway/blob/research/switch-ports-follow-the-device/docs/research/switch-ports-follow-the-device.md): MAB with a RADIUS-assigned VLAN, per switch family.
- [#22, one Wi-Fi code per device groups](https://github.com/aquamoth/wrenway/blob/research/one-wifi-code-per-device-groups/docs/research/one-wifi-code-per-device-groups.md): per-device keys with a VLAN each, on hostapd.
- [#74, the resolver](https://github.com/aquamoth/wrenway/blob/research/dns-resolver-and-dnsmasq/docs/research/dns-resolver-and-dnsmasq.md): Unbound's views per listener and per source.

The design it changes is [`docs/design/hal.md`](../design/hal.md). The REST API already says an access group owns its VLAN and subnet, allocated automatically ([`rest-api.md`](../design/rest-api.md)).

**How claims are marked.** A link is the primary source. **[tested]** means I ran it, see "How it was tested" below. **[inference]** is my own conclusion where no source says it. **[unverified]** is something I could not confirm.

## Summary

- **Topology: one VLAN-aware bridge.** Keep the one bridge `lan` and turn on `VLANFiltering=`. Today's LAN becomes VLAN 1, untagged on every served port. Each group VLAN is a `vlan` device on the bridge, such as `lan.20`, with the box's address in that subnet. Each served port gets its untagged VLAN (PVID) and its tagged VLANs from the core. networkd 257 does all of this from files, and changes a port's VLANs on `networkctl reload` [tested].
- **Per-VLAN services: one of each daemon.** One dnsmasq serves every VLAN; it picks the range by the interface a request came in on [tested]. One Unbound gets a listener per VLAN address. The captive redirect lands on the address of the VLAN the query came from [source, tested]. avahi needs each VLAN device in `allow-interfaces=`; reflection between VLANs stays off.
- **The firewall keys on the interface for group VLANs and on the hardware address on VLAN 1.** On a group VLAN the switch or AP already put the device there, so the VLAN is the group. On VLAN 1 the groups stay as today, by hardware address. Pause, black hole, rate limits and counters stay per hardware address everywhere. Every existing mechanism still works on tagged traffic [tested].
- **Devices on their VLAN: RADIUS with FreeRADIUS.** Switches use MAB with RFC 3580 attributes (#23). Access points use RADIUS or per-key VLANs (#22). On the box, FreeRADIUS 3.2.7 from trixie answers them from a users file the HAL writes. Unknown hardware addresses get the Untrusted VLAN.
- **A move needs a link bounce.** A device moved to another VLAN keeps its old address until its lease runs out, because nothing tells it to ask again [tested]. After a link bounce it asks at once, dnsmasq says "wrong network", and it has a new address in seconds [tested]. Every move must therefore end in a bounce: a RADIUS Disconnect or CoA, a deauthentication on Wi-Fi, or the box's own port taken down and up.
- **Migration is additive.** VLAN 1 is today's LAN, unchanged. Nothing moves until the owner adds a group VLAN and a trunk. The box's management and the switches' and APs' own management stay on VLAN 1.

## 1. Topology

### What the kernel and networkd offer

- **A VLAN-aware bridge** forwards "based on their destination MAC address and VLAN tag", both of which must match. VLAN filtering is off by default ([kernel bridge docs, VLAN](https://docs.kernel.org/networking/bridge.html#vlan)).
- **The default PVID** is the "VLAN ID applied to untagged and priority-tagged incoming packets", 1 by default ([kernel bridge docs, netlink attributes](https://docs.kernel.org/networking/bridge.html#bridge-netlink-attributes)).
- **The bridge itself is a port.** "Each of its slave devices and the bridge itself are ports of the switch" ([systemd.netdev(5), v257](https://www.freedesktop.org/software/systemd/man/257/systemd.netdev.html)).
- **networkd's settings:**
  - On the bridge's `.netdev`: `VLANFiltering=` and `DefaultPVID=` ([systemd.netdev(5)](https://www.freedesktop.org/software/systemd/man/257/systemd.netdev.html)).
  - On a port's `.network`, and on the bridge's own: `[BridgeVLAN]` with `VLAN=`, `PVID=` and `EgressUntagged=`. It "manages the VLAN ID configuration of a bridge master or enslaved device", and takes effect only with `VLANFiltering=` on ([systemd.network(5), v257](https://www.freedesktop.org/software/systemd/man/257/systemd.network.html)).
  - A `vlan` netdev with `[VLAN] Id=`, attached with `VLAN=` in the bridge's `[Network]` ([systemd.netdev(5)](https://www.freedesktop.org/software/systemd/man/257/systemd.netdev.html), [systemd.network(5)](https://www.freedesktop.org/software/systemd/man/257/systemd.network.html)).
- **Port isolation** exists per port: an isolated port "will be able to communicate with non-isolated ports only" ([kernel bridge docs](https://docs.kernel.org/networking/bridge.html#bridge-port-netlink-attributes)). networkd sets it with `[Bridge] Isolated=` ([systemd.network(5)](https://www.freedesktop.org/software/systemd/man/257/systemd.network.html)).

### What I saw [tested]

Files in `/run/systemd/network`, then `networkctl reload`:

- `lan.netdev`: `Kind=bridge`, `VLANFiltering=yes`, `DefaultPVID=1`.
- `lan.network`: `Address=192.0.2.1/24`, `VLAN=lan.20`, `[BridgeVLAN] VLAN=20`.
- `lan.20.netdev`: `Kind=vlan`, `Id=20`. `lan.20.network`: `Address=198.51.100.1/24`.
- `wp1.network` (a trunk): `Bridge=lan`, `[BridgeVLAN] VLAN=20`.
- `wp2.network` (an access port of VLAN 20): `Bridge=lan`, `[BridgeVLAN] VLAN=20`, `PVID=20`, `EgressUntagged=20`.
- `wp3.network` (an access port of VLAN 1): `Bridge=lan` only.

Every link came up `configured`. `bridge -j vlan show` gave, in short:

| Port | VLANs |
| --- | --- |
| `wp1` | 1 PVID untagged, 20 tagged |
| `wp2` | 20 PVID untagged (VLAN 1 removed) |
| `wp3` | 1 PVID untagged |
| `lan` (the bridge itself) | 1 PVID untagged, 20 tagged |

Changing `wp3.network` to `PVID=20` and running `networkctl reload` alone moved the port to VLAN 20 and took VLAN 1 off it. The link stayed up. iproute2 6.15's `bridge -j vlan show` gives JSON, so the readback can parse it.

### One VLAN-aware bridge or one bridge per VLAN

| | One VLAN-aware bridge | One bridge per VLAN |
| --- | --- | --- |
| Interfaces | one bridge, one `vlan` device per VLAN | a bridge per VLAN, plus a `vlan` device per trunk port per VLAN |
| A port's VLANs | a list on the port; changed in place [tested] | moving a port means moving it between bridges |
| Today's design | the bridge table, the black hole on each port, the HTB on `lan` and presence on `lan` all keep their place [tested] | each of them is multiplied by the number of bridges |
| Hardware offload | the model the kernel's switchdev drivers use **[inference]** | none |

**Recommendation: one VLAN-aware bridge**, the `lan` of today, with VLAN 1 as the native VLAN. A group VLAN is `lan.<id>`, which stays within the 15 characters of an interface name for every ID.

The core hands, per served port, its PVID and its tagged VLANs. Three kinds of port come out of it:

- **native**: VLAN 1 untagged only, as today;
- **access**: one group VLAN untagged;
- **trunk**: VLAN 1 untagged plus group VLANs tagged.

## 2. Per-VLAN services

### DHCP: one dnsmasq

- dnsmasq serves "more than one network" with one `--dhcp-range` each. For a directly connected network it takes the netmask "from the interface configuration" ([dnsmasq(8)](https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html)).
- Each request "is also tagged with the name of the interface on which the request arrived" ([dnsmasq(8)](https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html)). A `set:` tag on a range does the same per network.
- **[tested]** One dnsmasq with `interface=lan`, `interface=lan.20` and a range for each: an untagged client on the trunk got `192.0.2.x`. A tagged client on the trunk, and a client on the VLAN 20 access port, got `198.51.100.x`.
- **The options must become per network.** Today the HAL writes one `dhcp-option=option:router,<LAN address>` and one for the DNS server. With VLANs each range needs a `set:` tag and its own `router` and `dns-server` options **[inference]**.
- **Adding a VLAN restarts dnsmasq.** "SIGHUP does NOT re-read the configuration file" ([dnsmasq(8)](https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html)). The lease file keeps the leases across the restart. Today the HAL restarts it only when the LAN subnet changes; this adds "when the set of networks changes". That is a rare owner action.
- **One lease per device.** When the same hardware address took a lease on VLAN 20, its VLAN 1 lease left the lease file [tested]. A device moved between VLANs therefore holds one lease at a time, which is what the core wants.

### DNS: Unbound, a listener per VLAN

- Today Unbound listens on the LAN address and on `127.0.0.1`, with `interface-action: … allow` and no `access-control` line, and a captive listener on port 5053 (`hal.md`, standing rules).
- **Per-listener policy:** `interface-view` is "similar to access-control-view but for interfaces", and "any access-control*: option overrides all interface-*: options" ([unbound.conf(5)](https://unbound.docs.nlnetlabs.nl/en/latest/manpages/unbound.conf.html)). #74 tested both.
- **The redirect picks the VLAN's own address.** nft's `redirect` "always translates the destination address to the local host's one" ([nft(8)](https://www.netfilter.org/projects/nftables/manpage.html)). In prerouting the kernel takes the first address of the incoming device ([`nf_nat_redirect.c`, v6.12](https://github.com/torvalds/linux/blob/v6.12/net/netfilter/nf_nat_redirect.c#L58-L75)). **[tested]**: a query from VLAN 20 to an outside address, port 53, redirected to `:5053`, reached a listener bound to `198.51.100.1:5053` only.

**Recommendation:**

- Give Unbound two listeners per VLAN address, port 53 and port 5053, each with `interface-action: allow`. Write no `access-control` line for the LAN side, as today.
- Redirect every DNS query from a group VLAN, to any address, to `:53`. It then lands on that VLAN's own listener, and the listener's view is the group's DNS policy. A captive group's redirect goes to `:5053` as today.
- On VLAN 1, groups stay by hardware address, and #74's plan of a port per group applies there.
- `router.home.arpa` is answered in each VLAN's view with that VLAN's address of the box. **[tested]** with a `local-data` line in a view.
- Adding a VLAN restarts Unbound, as a new LAN subnet does today. #74 found that new listeners come only with a restart.

**An alternative that avoids the restart [tested]:** `interface-automatic: yes` with `interface-automatic-ports: "53 5053"` listens on every current and future address. An address added after start was answered at once. Policy then goes by source subnet with `access-control-view`, and `fast_reload` moved a subnet out of its view. Two things count against it:

- The manual calls it "experimental" ([unbound.conf(5)](https://unbound.docs.nlnetlabs.nl/en/latest/manpages/unbound.conf.html)).
- It listens on the WAN address too, leaving only the firewall and `access-control` between Unbound and the WAN.

Adding a VLAN is rare, so the restart is the simpler price.

### The captive group on a VLAN

- The setup group exists only until Activate, when every device is still on VLAN 1. So captive VLANs are not needed for first boot.
- A captive group on a group VLAN later works the same way [tested]: `iifname "lan.<id>"` in the captive chain, redirected to that VLAN's `:5053` and `:80`.
- The doorway answers for the box's own names. The certificate names no LAN address ([`first-boot.md`](../design/first-boot.md)), so another address per VLAN changes nothing there.

### mDNS (avahi)

- `allow-interfaces=` lists the interfaces avahi uses. `enable-reflector=` reflects mDNS "to all local network interfaces" and defaults to no. `reflect-filters=` limits reflection by service name ([avahi-daemon.conf(5), trixie](https://manpages.debian.org/trixie/avahi-daemon/avahi-daemon.conf.5.en.html)).
- Today avahi publishes `router.local` "only on the LAN bridge", from the image's static `/etc/avahi/avahi-daemon.conf` (`hal.md`). `/etc` is read-only. So for VLANs:
  - the HAL must write avahi's configuration into its runtime directory, with a drop-in pointing avahi at it, as it does for Unbound;
  - it restarts avahi when the set of VLANs changes **[inference]**.
- Whether avahi answers `router.local` with the address of the interface the query came in on is **[unverified]**; I could not run avahi in the container (the host's AppArmor profile confines it there, as `testing.md` notes).

**Recommendation:** no reflection. Today the bridge table already keeps multicast within a group that reaches itself, so mDNS never crossed groups. VLANs keep that. Discovery between groups is already on the "Room to grow" list in `hal.md`. `reflect-filters=` is the tool for it then.

### The firewall (nftables)

Every mechanism of today was tried on a trunk with tagged frames [tested]:

| Today's mechanism | On VLANs | Result |
| --- | --- | --- |
| Black hole, `netdev` ingress on each port, `ether saddr @set drop` | a black-holed address on the trunk, sending tagged frames | dropped; `ether saddr … vlan id 20` also matched in the same chain |
| Bridge table, `ct` and `ip` matches between served ports | a tagged client on the trunk to a client on the VLAN 20 access port | `ct state new`, `ip saddr` and `vlan id 20` all matched in the bridge `forward` hook |
| inet table, routed traffic | VLAN 1 to VLAN 20 and back | `iifname "lan"`/`oifname "lan.20"` matched both ways |
| Captive redirect | from `lan.20` | landed on `lan.20`'s address |

nft's manual says the `vlan` expression does not work in the `ip`, `ip6` and `inet` families, and to "match the vlan interface name instead, using the meta iif or meta iifname expression" ([nft(8), VLAN header expression](https://www.netfilter.org/projects/nftables/manpage.html)). `iifname` also matches an interface that doesn't exist yet, and again when it comes back ([nft(8)](https://www.netfilter.org/projects/nftables/manpage.html)). The HAL already matches ports by name.

**Recommendation: mark the group by interface on group VLANs, and by hardware address on VLAN 1.**

- **inet table:** a connection from `lan.<id>` gets its group's `ct mark` from an `iifname vmap`. A connection from `lan` (VLAN 1) gets it from `ether saddr vmap @groups`, as today. Every later check keys on the mark, so reachability, internet off and NAT don't change.
- **bridge table:** traffic within one group VLAN stays within one group. The table's only job there is "does this group reach itself", which Visitors' does not. Match it with `vlan id`.
- **Infrastructure isolation is not the box's job.** Two Visitors devices on the same downstream switch or AP never pass the box. Visitors' "isolated from each other" needs the switch's port isolation or the AP's client isolation **[inference]**. That is a setting for the adoption plugin or the owner. The box can only isolate its own ports (`Isolated=`).
- **Per device, by hardware address, everywhere:** pause, black hole, rate limits, counters. A device's frames carry its address on any VLAN.
- **A device whose VLAN and hardware address disagree:** on a switch with no MAB, or after a stale RADIUS answer, a device placed in group A can sit on VLAN B. The VLAN decides, since the device's address is in VLAN B's subnet. The core should show the mismatch, as #23 suggested for ports of the wrong group **[inference]**.
- **RADIUS from infrastructure only:** UDP 1812 and 1813 reach the box only from the infrastructure's addresses on VLAN 1, as management does from groups that have it.

### Rate limits, counters, presence, hearing

- **Download shaping stays on `lan`.** Traffic routed out of `lan.20` passes `lan`'s root qdisc and `lan`'s `netdev` egress chain [tested]. An HTB class on `lan` counted the routed pings into VLAN 20, and the egress chain matched by `ether daddr`. So the `throttle_down` chain and the HTB keep their place.
- **Upload shaping** is on the WAN port and is unchanged.
- **Presence** follows the neighbour table "on the LAN bridge". With VLANs each `lan.<id>` has its own neighbours, so presence must follow every VLAN device **[inference]**.
- **Hearing** uses a packet socket on every port. A tagged frame still carries its source hardware address first, as the `netdev` test shows. Whether the HAL's classic BPF filter, which reads fixed offsets, handles tagged frames the same way is **[unverified]**. With VLAN offload the kernel hands the tag outside the frame, but that depends on the NIC.
- **The probe** for another router asks untagged, so it sees only VLAN 1. Another router on a group VLAN would go unnoticed **[inference]**. That is rare enough to accept.

### What changes in `hal.md`, area by area

| Area | Change |
| --- | --- |
| Networks | Takes the networks too: VLAN ID, subnet and the box's address for each. Per served port it takes the PVID and the tagged VLANs. VLAN 1 is the LAN subnet as today. The HAL renders `VLANFiltering=yes`, a `lan.<id>` netdev and network per VLAN, and `[BridgeVLAN]` per port. Readback adds `bridge -j vlan show`. |
| Reachability | Each group VLAN maps to its group (`iifname vmap`). VLAN 1 keeps groups by hardware address. The bridge table matches `vlan id` for groups that don't reach themselves. |
| DHCP | One range, one tag and its own options per network. dnsmasq listens on every network's interface. |
| DNS (standing rules) | Unbound gets listeners on every network's address, ports 53 and 5053. Each group VLAN's DNS is redirected to its own address. |
| RADIUS | FreeRADIUS answers the VLAN for each hardware address (section 3). |
| Rate limits, Internet off, Counters | No change: by hardware address or by mark. |
| Observations | Presence follows every VLAN device. A lease carries its network. |
| Capabilities | "VLANs on a port", which `hal.md` already names. |

## 3. Devices on their VLAN

### The attributes

- RFC 3580 assigns a VLAN with `Tunnel-Type=VLAN (13)`, `Tunnel-Medium-Type=802` and `Tunnel-Private-Group-ID=VLANID`. The ID is 1 to 4094, "encoded as a string" ([RFC 3580 §3.31](https://www.rfc-editor.org/rfc/rfc3580#section-3.31)).
- `Session-Timeout` with `Termination-Action = RADIUS-Request` sets how often a port authenticates again ([RFC 3580 §3.17](https://www.rfc-editor.org/rfc/rfc3580#section-3.17)).
- RFC 5176 Disconnect and CoA messages let the server end or change a session ([RFC 5176](https://www.rfc-editor.org/rfc/rfc5176)).

### Switches

#23 covers them in full. In short:

- **MAB with a RADIUS-assigned VLAN** works on Netgear GS108T v3, TP-Link Omada switches, MikroTik CRS3xx on RouterOS, and UniFi Lite, Standard and Pro.
- **It is missing** on Zyxel GS1900 and XMG1915, the Netgear "Plus" class, MikroTik SwOS, and UniFi Flex and Ultra. Their ports carry one VLAN set by hand.
- **Several devices behind one port** get their own VLAN only on switches with per-MAC authentication, and that is unverified on hardware.
- **CoA for 802.1X sessions** is unverified on every family.

### Access points

- **hostapd** with `dynamic_vlan` takes the VLAN from the RFC 3580 attributes. `vlan_tagged_interface` names where the tagged packets appear, and hostapd "creates a bridge for each VLAN" ([hostapd.conf](https://git.w1.fi/cgit/hostap/plain/hostapd/hostapd.conf)).
- **Per-key VLANs:** the same mode assigns the VLAN "based on WPA/WPA2 passphrase from wpa_psk_file or vlan_id parameter from sae_password" ([hostapd.conf](https://git.w1.fi/cgit/hostap/plain/hostapd/hostapd.conf)). #22 recommends that per-device key design. It needs no RADIUS at all: an OpenWrt AP's key file carries the VLAN.
- **Disconnect:** hostapd accepts RFC 5176 Disconnect messages on `radius_das_port` ([hostapd.conf](https://git.w1.fi/cgit/hostap/plain/hostapd/hostapd.conf)).
- **UniFi and Omada** assign VLANs per key or by RADIUS on their own controllers (#22).
- **Every AP's uplink** is a trunk carrying every group VLAN it serves, never a MAB port (#23).

### The RADIUS server on the box

Three candidates:

| | FreeRADIUS 3.2.7 (trixie) | hostapd's own RADIUS server (trixie's `wpa` 2.10) | Our own, in the HAL |
| --- | --- | --- | --- |
| MAB | yes; the `files` module matches the user name, with a `DEFAULT` entry for everyone else (#23) | yes: a `MACACL` user, whose password must match `User-Password` ([`radius_server.c`](https://git.w1.fi/cgit/hostap/plain/src/radius/radius_server.c), [`config_file.c`](https://git.w1.fi/cgit/hostap/plain/hostapd/config_file.c)) | to write |
| VLAN attributes | yes | `radius_accept_attr=` per user ([hostapd.eap_user](https://git.w1.fi/cgit/hostap/plain/hostapd/hostapd.eap_user)) | to write |
| MAC formats | normalised by `rewrite_calling_station_id` (#23) | none; the user name must match exactly | to write |
| Accounting, as a location feed | yes | yes | to write |
| Reload without restart | `radmin` `hup files`; the module is `RLM_TYPE_HUP_SAFE` ([radmin(8)](https://raw.githubusercontent.com/FreeRADIUS/freeradius-server/release_3_2_7/man/man8/radmin.8), [`rlm_files.c`](https://github.com/FreeRADIUS/freeradius-server/blob/release_3_2_7/src/modules/rlm_files/rlm_files.c#L538)) | SIGHUP **[unverified]** | to write |
| BlastRADIUS (CVE-2024-3596) | `require_message_authenticator` and `limit_proxy_state` ([FreeRADIUS security](https://www.freeradius.org/security/)) | **[unverified]** for 2.10 | to write |
| Debian package | `freeradius` 3.2.7+dfsg-1+deb13u2 ([sources.debian.org](https://sources.debian.org/src/freeradius/)) | `hostapd`, from `wpa` 2:2.10-24 ([sources.debian.org](https://sources.debian.org/src/wpa/)) | none |

hostapd's server would need every MAC format a switch might send written out as its own user, and it has no catch-all for unknown addresses **[inference from the source]**.

**Recommendation: FreeRADIUS**, as #23 said:

- The HAL writes the users file into its runtime directory: one entry per known hardware address with its group's VLAN, and a final `DEFAULT` entry with the Untrusted VLAN.
- It reloads the file with `radmin`'s `hup files`.
- It listens only on VLAN 1's address, and the firewall lets only infrastructure reach it.
- A move also sends a Disconnect where the switch or AP supports one (section 4).
- FreeRADIUS is a large package for one small job. It belongs in the image only once the first VLAN feature ships, or in an OS component if VLANs become a plugin **[inference]**.

### The box's own ports

The box is a switch the HAL controls directly, so it needs no RADIUS. The core sets each served port's PVID:

- a port with one known device behind it can follow that device's group, like a switch whose PVID is pushed (#23, section 2);
- a port with several devices behind it stays native, and its devices are grouped by hardware address as today.

Giving each hardware address its own VLAN on one of the box's ports (a `tc` `vlan push` by source address, say) is possible in principle and **[unverified]**. Nothing needs it yet.

## 4. Migration and failure modes

### Moving from today's single LAN

- **Nothing changes until the owner adds a VLAN.** VLAN 1 untagged on every port is exactly today's bridge [tested: the native port and the trunk's untagged side got VLAN 1 addresses]. A trixie kernel and networkd support all of it, so the switch to `VLANFiltering=yes` can come with the first VLAN, or before it.
- **Order matters.** #23's rules for a switch apply to the box's own trunk too:
  1. The group VLANs first.
  2. Then the trunk to the switch, carrying VLAN 1 untagged.
  3. Then RADIUS.
  4. Then MAB on one test port.
  5. Then the other access ports.

  Every step that can cut off management is a risky change, under the confirm window.
- **Never retag VLAN 1.** The switch's management address, the APs' and the box's own all live there. A native-VLAN mismatch between the box and a switch cuts off both the switch and everything behind it **[inference]**. So VLAN 1 stays untagged on every trunk, and its ID is not the owner's to change.

### The box's own management on a VLAN

- **Management access stays a group rule.** The box has an address on every VLAN. nftables already lets ports 80 and 443 through only from groups with management access, and that keys on the mark, which a group VLAN sets.
- **The names work on every VLAN.** `router.home.arpa` is answered per view with the VLAN's own address [tested]. `router.local` follows avahi's `allow-interfaces` (above). The certificate names no address, so nothing changes there.
- **A separate management VLAN for infrastructure is not recommended.** It means reconfiguring every switch's management and is the easiest way to lock the owner out. VLAN 1 already is that network.

### A device moved between groups

What I measured [tested], with dhcpcd 10.1 as the client, a two-minute lease, and the access port's PVID changed by networkd:

| Step | What happened |
| --- | --- |
| Port moved from VLAN 1 to VLAN 20, no bounce | nothing: after 8 s the device still had its VLAN 1 address |
| Then the link bounced (1 s down) | dhcpcd: "carrier acquired", "rebinding lease"; dnsmasq: `DHCPNAK(lan.20) … wrong network`; a new VLAN 20 lease 7.6 s after the bounce began |
| Port moved back, no bounce, left alone | the renewal went out unicast at T1, from the old address. dnsmasq on `lan` ACKed it, but the ACK never reached the device; it was addressed to the old VLAN 20 address, which the box routes out of `lan.20` **[inference]**. dhcpcd: "failed to renew", then "lease expired". A new lease only after **125 s**, about the whole lease. |

The NAK is what RFC 2131 asks for: on a REQUEST from a rebooting client, the server "SHOULD send a DHCPNAK message to the client if the 'requested IP address' is incorrect, or is on the wrong network" ([RFC 2131 §4.3.2](https://www.rfc-editor.org/rfc/rfc2131#section-4.3.2)). T1 is half the lease by default ([RFC 2131 §4.4.5](https://www.rfc-editor.org/rfc/rfc2131#section-4.4.5)). dnsmasq's default lease is one hour ([dnsmasq(8)](https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html)). So without a bounce, a moved device can be stranded for up to an hour.

The server can't push the client either. FORCERENEW "MUST be authenticated" ([RFC 3203 §6](https://www.rfc-editor.org/rfc/rfc3203#section-6), [RFC 6704](https://www.rfc-editor.org/rfc/rfc6704)), and dnsmasq documents no FORCERENEW. Home devices rarely support it **[unverified]**.

**Recommendation: every move ends in a bounce of the device's link.**

| Attachment point | How |
| --- | --- |
| The box's own port | the HAL takes the port down and up after changing its PVID. A `networkctl reload` alone leaves the link up [tested]. |
| A switch with MAB | a RADIUS Disconnect where supported. Else a short `Session-Timeout` bounds the delay, or `ifAdminStatus` down and up over SNMP. Per family, see #23. |
| An AP | a deauthentication (hostapd `deauthenticate`, or a Disconnect to its DAS port). The device reconnects on the new VLAN (#22). |
| A switch without MAB | the owner replugs the device. The core says so. |

A shorter lease on group VLANs only shortens the worst case, at the cost of more DHCP traffic. It is not needed if the bounce always happens.

### What breaks

- **A group VLAN missing on a trunk:** the device gets no address. The box sees no DHCP from it at all. The core can only notice that a device RADIUS placed on that VLAN never took a lease **[inference]**.
- **RADIUS unreachable:** ports already authorised keep their VLAN until they authenticate again. What each switch does then is mostly undocumented (#23). The box is the router too, so while it is down only traffic within one VLAN on one switch still flows.
- **A stale VLAN after a move without a bounce:** stranded until the lease runs out [tested].
- **Visitors on the same switch or AP see each other** unless that equipment isolates them (section 2).
- **A MAC copied from a trusted device** gets that device's VLAN. MAB is identification, not authentication (#23).
- **One hardware address on two VLANs at once** keeps only one lease in dnsmasq's file [tested]. An AP or a host with tagged sub-interfaces does that; its other address keeps working but is not in the lease list **[inference]**.
- **Adding or removing a VLAN restarts dnsmasq and Unbound.** The leases survive. Unbound's cache does not.

## How it was tested

- **Where:** rootless podman, the behaviour suite's `debian:trixie` image with systemd as PID 1, plus `dhcpcd-base` 1:10.1.0-11+deb13u5 for a client that does what desktop systems do on a link change. Kernel 7.0 on the host; the box runs trixie's 6.12, and VLAN filtering is far older than both **[inference]**.
- **Versions:** systemd 257.13, dnsmasq 2.91, Unbound 1.26.2, nftables 1.1.3, iproute2 6.15.
- **The box:** three veths (`wp1` a trunk, `wp2` an access port of VLAN 20, `wp3` an access port of VLAN 1), each with a client namespace at the far end. One client had a tagged `vlan` device on the trunk with the same hardware address. VLAN 1 was `192.0.2.0/24` and VLAN 20 `198.51.100.0/24`.
- **Not run:** avahi (AppArmor confines it in the container), FreeRADIUS, hostapd, any real switch or AP.

## Not verified

- Whether avahi answers `router.local` per interface with that interface's address.
- Whether the hearing task's classic BPF filter handles tagged frames on NICs that don't offload the tag.
- hostapd's RADIUS server: reload on SIGHUP, and BlastRADIUS protection in 2.10.
- Per-MAC VLANs behind one switch port, CoA and Disconnect per switch family, and switch behaviour with RADIUS down. All from #23, still untested on hardware.
- A per-address VLAN on the box's own ports with `tc`.
- How common FORCERENEW support is in home devices.

## Sources

- Linux kernel, "Ethernet Bridging": <https://docs.kernel.org/networking/bridge.html>
- Linux kernel v6.12, `net/netfilter/nf_nat_redirect.c`: <https://github.com/torvalds/linux/blob/v6.12/net/netfilter/nf_nat_redirect.c>
- systemd 257, systemd.netdev(5): <https://www.freedesktop.org/software/systemd/man/257/systemd.netdev.html>
- systemd 257, systemd.network(5): <https://www.freedesktop.org/software/systemd/man/257/systemd.network.html>
- nftables, nft(8): <https://www.netfilter.org/projects/nftables/manpage.html>
- dnsmasq(8): <https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html>
- Unbound, unbound.conf(5): <https://unbound.docs.nlnetlabs.nl/en/latest/manpages/unbound.conf.html>
- avahi-daemon.conf(5), Debian trixie: <https://manpages.debian.org/trixie/avahi-daemon/avahi-daemon.conf.5.en.html>
- hostapd: `hostapd.conf` <https://git.w1.fi/cgit/hostap/plain/hostapd/hostapd.conf>, `hostapd.eap_user` <https://git.w1.fi/cgit/hostap/plain/hostapd/hostapd.eap_user>, `src/radius/radius_server.c` <https://git.w1.fi/cgit/hostap/plain/src/radius/radius_server.c>, `hostapd/config_file.c` <https://git.w1.fi/cgit/hostap/plain/hostapd/config_file.c>
- FreeRADIUS 3.2.7: `radmin.8` <https://raw.githubusercontent.com/FreeRADIUS/freeradius-server/release_3_2_7/man/man8/radmin.8>, `rlm_files.c` <https://github.com/FreeRADIUS/freeradius-server/blob/release_3_2_7/src/modules/rlm_files/rlm_files.c>, security notes <https://www.freeradius.org/security/>
- Debian trixie packages: <https://sources.debian.org/src/freeradius/>, <https://sources.debian.org/src/wpa/>
- RFC 2131, DHCP: <https://www.rfc-editor.org/rfc/rfc2131>
- RFC 3203, DHCP reconfigure extension: <https://www.rfc-editor.org/rfc/rfc3203>
- RFC 6704, Forcerenew nonce authentication: <https://www.rfc-editor.org/rfc/rfc6704>
- RFC 3580, IEEE 802.1X RADIUS usage guidelines: <https://www.rfc-editor.org/rfc/rfc3580>
- RFC 5176, Dynamic authorization extensions to RADIUS: <https://www.rfc-editor.org/rfc/rfc5176>
