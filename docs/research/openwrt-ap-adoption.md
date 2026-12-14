# Adopting a factory OpenWrt router as a wired access point

**No stock router build examined qualifies for automatic recovery on power loss through LuCI alone.** For [#232](https://github.com/aquamoth/wrenway/issues/232), start with a separately identified 25.12.6 lab router image with recovery built in. Keep ordinary factory routers on hand setup until the same guarantee is demonstrated or the owner explicitly accepts a physical factory reset for interrupted adoption. That exception would change [Adopted](../../CONTEXT.md) and [ADR 0005][adopt]. This is source research, with no lab or hardware run.

## Why the switch sequence cannot guarantee recovery

The [lab][lab] uses x86-64 ImageBuilder 25.12.6 with a switch board overlay and removes dnsmasq, odhcpd and PPP. The [stock x86 manifest][manifest] includes router services and LuCI but no wpad. The [driver][driver] expects an existing VLAN-aware switch bridge, sets the password before moving management, then uses a 180-second rollback timer. The [behaviour test][test] exercises timeout with undo while the switch stays up. The [fake][fake] restores factory credentials on power loss before confirmation.

- In [25.12.6's rpcd][version], [apply][apply] snapshots and **commits each changed file** to `/etc/config` in sequence, triggers reloads, then arms an in-process timer. Confirmation by the applying session discards snapshots. [Snapshots][paths] live under [volatile run storage][run]. A power cut can leave some or all changes on disk. [Restarting rpcd][restart] loses the timer. A live timeout can restore staged deltas to the original session, so verify rollback from a fresh session. The [base ACL][base] grants apply and confirm but does not list rollback.
- [LuCI setPassword][passwd] runs BusyBox passwd immediately. Setting an empty password back can leave a hash, distinct from [an unset password][login]. [Disabling init services][init] changes persistent links. [Package hooks][hooks] can commit defaults and start services. None belongs to the UCI rollback. The [engine][engine] keeps the password only **after** remote confirmation, leaving a crash or store failure gap.

## Offer and cable

1. **Isolate before connecting power or cable.** Connect a single LAN port and leave WAN empty. [Factory WAN input is rejected][fw]. [LAN DHCP][dhcp] checks for a competing server with a short, cached probe, and [IPv6 can advertise independently][ra]. Require a dedicated isolated segment per candidate or equivalent filtering at its first switch port, including during reset and rollback. Permit the appliance's probe and tagged management path while blocking factory traffic to peers. Filtering at the appliance misses traffic switched locally. If isolation is unavailable, stop before connection.
2. Keep the [HAL's][hal] untagged ARP discovery and relay per responding hardware address, including its subnet overlap refusal. A relay disambiguates identical factory addresses but provides no isolation. Separate provisioning VLANs would need a corresponding probe path. Use [port counters][read] and [nearest-first placement][order]. Check each ancestor and the actual trunk to the selected port, including when adding an AP after switch adoption. Refuse ambiguous uplinks. Require trust and retain [owner overrides][trust], Black hole and over-Wi-Fi exclusions. Serialize jobs and recheck on explicit **Adopt**.
3. Give routers a distinct profile and `AccessPoint` kind. [Discovery][find] records switches, [eligibility][offer] requires one and [profile lookup][profiles] takes the first matching prefix. Match a tested board, target, revision, image capabilities and recovery support through pinned HTTPS ubus. Use the [OpenWrt discovery exception][adopt] for read-only inspection with an empty root password. Compare the normalized [board layout][board], [static br-lan and separate DHCP WAN][generate], DHCP, firewall and [wireless settings][wifi] with that image’s factory defaults. Allow generated identities. Reject unexplained edits, extra networks, active radios or missing grants. Empty login, radio presence and release alone cannot prove freshness. Repeat inspection on Adopt. Leave uncertain or configured routers untouched. A radio-less fixture proves configuration only.

## Proposed transaction for a supported image

1. **Before mutation**, verify [method][base] and [config permissions][acl]. Journal the hardware identity, certificate pin, intended generation and random password durably on the appliance. Follow [ADR 0007][pin] for access, backups and redaction. Require a recovery mechanism built into the AP image, beyond stock rpcd. Keep the last complete generation intact, trial changes in volatile storage, revert on timeout or boot before services start, and switch generations atomically only after proof. Include credentials, service startup and forwarding settings. Installing a recovery package during adoption already changes the baseline.
2. **Trial on the isolated link.** Check the pin before sending secrets at either address. Trial the new password under recovery protection, verify new root login succeeds and empty login fails, then invalidate earlier sessions. Stop DHCP and DNS serving, DHCPv6, RA and NDP relay. Set [dnsmasq][disable] instances to `disabled=1`, LAN `ignore=1` and `dhcpv4`, `dhcpv6`, `ra` and `ndp` to `disabled`. Remove WAN/WAN6, prefix delegation, masquerading and forwarding. Turn off [kernel forwarding in both families][sysctl] before retiring the router firewall. Keep management unreachable from data ports, including IPv6 link-local. Verify service state and silence on the wire. Retain the AP's DHCP **client**.
3. Build [bridge VLANs][netifd] from the [plan][plan]. Keep LAN untagged with PVID 1 on the uplink, tag Infrastructure and the planned group VLANs, keep ordinary edge ports off Infrastructure. Preserve the observed bridge hardware address. Move management alone to DHCP on `br-lan.<Infrastructure VID>`, removing static addresses and prefix assignment. Stage one household name and key across supported radios, preserving hardware options. Replace the factory `wifi-iface` binding to `lan` with a data-only network, never management. Keep Wi-Fi disabled until Activate. For later adoptions enable it immediately per [the map][map]. [Basic wpad][basic] excludes RADIUS. Use the group subnet fallback or prebuild and test [full support][full]. Provider [conflicts][packages] rule out assuming a harmless in-place addition.
4. **Prove before saving.** Read staged values back in the writing session. During the trial independently check the expected lease, fresh tagged traffic from that identity and pinned HTTPS at the new address. Use a fresh authenticated session to compare UCI, the interface dump, [live bridge membership][bridge], service and radio status. Check factory management has disappeared. Only then commit locally on the AP and finalize the appliance record. On lost replies or core restart, reconcile the journal against the pinned AP's committed generation at either path. Never blindly reset credentials or report success from a lease alone.
5. On failure discard staging or revert the trial, verify the previous generation and retain isolation until safe. For later drift compare only owned settings on trusted Adopted APs against the current intended revision. Reapply differences through the same safeguards, notify the owner, retry stale APs on return and respect [pending Wi-Fi confirmation and reversion][map]. Stop on changed pin or rejected credentials. Leave Reported items alone.

**Proof still needed** — Interrupt every step including commit and acknowledgement, restart core and AP independently, then check credentials, boot services, isolation and reachability. Test two identical factory addresses behind switches, WAN miswiring, tagged management failure and loss of power during drift repair. Verify physical port counters, bridge identity, actual association, group traffic and roaming separately from saved wireless settings.

[adopt]: ../adr/0005-adoption-confirms-itself-and-the-router-keeps-the-credentials.md
[pin]: ../adr/0007-the-router-keeps-each-adopted-switchs-password-and-certificate.md
[trust]: ../adr/0006-the-owner-can-untrust-any-switch-or-access-point.md
[order]: ../adr/0009-a-chain-of-switches-is-adopted-nearest-the-router-first.md
[map]: https://github.com/aquamoth/wrenway/issues/231
[lab]: ../../xtask/src/lab/switch.rs
[manifest]: https://downloads.openwrt.org/releases/25.12.6/targets/x86/64/openwrt-25.12.6-x86-64.manifest
[driver]: ../../crates/core/src/adoption/openwrt/mod.rs
[test]: ../../crates/behaviour/tests/behaviour/openwrt.rs
[fake]: ../../crates/fakes/src/openwrt.rs
[engine]: ../../crates/core/src/engine/adopting.rs
[hal]: ../../crates/debian-hal/src/factory.rs
[read]: ../../crates/core/src/adoption/openwrt/read.rs
[find]: ../../crates/core/src/engine/factory.rs
[offer]: ../../crates/core/src/adoption/mod.rs
[profiles]: ../../crates/core/src/profiles.rs
[plan]: ../../crates/core/src/plan.rs
[version]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/system/rpcd/Makefile#L13-L16
[apply]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/uci.c#L1455-L1741
[paths]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/include/rpcd/uci.h
[run]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/base-files/Makefile#L222-L228
[restart]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/main.c#L103-L134
[login]: https://github.com/openwrt/rpcd/blob/d99f703e4035d03fbcfbada3cb697db346c2b984/session.c#L828-L860
[base]: https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/root/usr/share/rpcd/acl.d/luci-base.json
[acl]: https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-mod-network/root/usr/share/rpcd/acl.d/luci-mod-network.json
[passwd]: https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/root/usr/share/rpcd/ucode/luci#L467-L477
[init]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/base-files/files/etc/rc.common#L38-L54
[hooks]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/base-files/files/lib/functions.sh#L354-L412
[fw]: https://github.com/openwrt/firewall4/blob/b6e5157527d361f99ad52eaa6da273cb0f2dfd59/root/etc/config/firewall#L1-L37
[dhcp]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/dnsmasq/files/dnsmasq.init#L108-L125
[disable]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/dnsmasq/files/dnsmasq.init#L908-L912
[ra]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/odhcpd/files/odhcpd.defaults#L100-L139
[board]: https://github.com/openwrt/openwrt/blob/v25.12.6/target/linux/ramips/mt7621/base-files/etc/board.d/02_network
[generate]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/base-files/files/bin/config_generate#L95-L218
[wifi]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/config/wifi-scripts/files/lib/wifi/mac80211.uc#L88-L124
[sysctl]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/base-files/files/etc/sysctl.d/10-default.conf
[netifd]: https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/config.c#L431-L536
[bridge]: https://github.com/openwrt/netifd/blob/cbb83a1857407a28a63dc09412a1f209195914ef/bridge.c#L1109-L1144
[basic]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/files/hostapd-basic.config#L191-L206
[full]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/files/hostapd-full.config#L191-L206
[packages]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/Makefile#L269-L292
