# Two wired access points and a simulated Wi-Fi client

[Question #234](https://github.com/aquamoth/wrenway/issues/234) · [Household Wi-Fi
decisions](https://github.com/aquamoth/wrenway/issues/231)

**Try one OpenWrt VM and one Debian station over a private TCP medium first.** A guest-only design is
plausible. This is a source review, with no lab run. The first experiment must demonstrate a scan, a protected
join and DHCP across those two kernels before relying on it for roaming.

## Where the medium lives

- The [hands-on lab](../development/lab.md) runs separate QEMUs inside one rootless namespace. Its [taps and
  bridges](../../xtask/src/lab/namespace.rs) carry Ethernet. [Linux
  hwsim](https://wireless.docs.kernel.org/en/latest/en/users/drivers/mac80211_hwsim.html) copies frames among
  radios on the same channel within a kernel and [checks their creation
  group](https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/virtual/mac80211_hwsim.c#L1818-L1840).
  Two radios in one guest can test hostapd against a local supplicant. That bypasses the separate AP guests.
  Loading hwsim independently in each VM gives each its own medium.
- The [behaviour box and clients](../../crates/behaviour/src/testbed/mod.rs) use rootless Podman, namespaces
  and veths. [OpenWrt](../../crates/behaviour/src/testbed/openwrt.rs) runs in another container with
  out-of-band management. All share the host kernel. The [switch
  rootfs](../../crates/behaviour/openwrt/Containerfile) strips router services, so use a separate router
  fixture for adoption. Container root [cannot load a host
  module](https://man7.org/linux/man-pages/man7/user_namespaces.7.html). Even with hwsim present,
  independently created radio groups remain isolated. Keep this suite independent of host radios.
- The [planned simulator](../design/testing.md) has a [TCP
  mode](https://github.com/Raizo62/vwifi/tree/c3822baaae468b7d5c50be78431f9ad8ec49cbeb#method-2--with-tcp).
  Build vwifi with `ENABLE_VHOST=OFF` to avoid host vsock requirements. Run `vwifi-server` inside the
  Debian station guest. Run one `vwifi-client` per radio guest, targeting loopback on the station and its
  relay address elsewhere. Use a dedicated tap bridge with static, distinct endpoints. Allow only relay TCP between guests, no
  forwarding, gateway, DHCP or management. Keep this NIC outside OpenWrt LAN/WAN, [desktop
  DHCP](../../lab/client/mkosi.extra/usr/lib/systemd/network/80-lab-client.network) and the [HAL port
  table](../../crates/debian-hal/src/ports.rs) (explicitly list the two real ports). With Wi-Fi down the
  station must lose all household access.

## Reproducible fixture

1. Reuse [the chain](../../xtask/src/lab/chain.rs). Router port 2 feeds switch 1 `lan4`, switch 1 `lan2` feeds
   switch 2 `lan4`. Keep the wired recovery desktop on switch 1 `lan1`. Connect AP A to switch 1 `lan3` and AP
   B to switch 2 `lan2` with both switches present. Give the station guest no household cable. Drive it
   through the [guest agent](../../xtask/src/lab/agent.rs). Adopt switches nearest first, then attach one
   factory AP at a time. Filter factory DHCP offers on that switch port until adoption. Check the Infrastructure lease and in-band
   management through each trunk before saving.
2. Reuse the [pinned OpenWrt 25.12.6 ImageBuilder and independent disk overlays](../../xtask/src/lab/switch.rs), omitting the
   switch board overlay and package removals. Use [generic router
   LAN](https://github.com/openwrt/openwrt/blob/v25.12.6/package/base-files/files/etc/board.d/99-default_network)
   for adoption, leave WAN unplugged and reserve a third NIC for the medium. Keep [factory
   services](https://downloads.openwrt.org/releases/25.12.6/targets/x86/64/openwrt-25.12.6-x86-64.manifest)
   until adoption retires them. Add [matching
   kmod-mac80211-hwsim](https://downloads.openwrt.org/releases/25.12.6/targets/x86/64/kmods/6.12.112-1-b4125196ecec75391093e1e2edeba490/),
   [wpad-openssl, iw-full and
   hostapd-utils](https://downloads.openwrt.org/releases/25.12.6/packages/x86_64/base/). The [full
   build](https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/files/hostapd-full.config)
   includes FT and dynamic VLAN support. Cross-build the pinned client and libnl for the matching musl SDK
   ([upstream recipe targets 25.12.2](https://github.com/Raizo62/vwifi/wiki/Install-on-OpenWRT-X86_64)).
   Verify dependencies and disk fit.
3. Both [router](../../image/mkosi.conf) and [desktop](../../lab/client/mkosi.conf) use Debian 13 amd64.
   Verify hwsim in the built [kernel](https://deb.debian.org/debian/dists/trixie/main/Contents-amd64.gz).
   Include `iw`, the relay tools and [Debian's OWE/FT-capable
   packages](https://deb.debian.org/debian/pool/main/w/wpa/wpa_2.10-24.debian.tar.xz) (`hostapd` on the
   router, `wpasupplicant` on the station). Add WLAN DHCP. Keep simulation in lab profiles. Start hwsim with
   `radios=0` as the initial module setting, [create one stable, unique radio per
   participant](https://github.com/Raizo62/vwifi/blob/c3822baaae468b7d5c50be78431f9ad8ec49cbeb/src/addinterfaces.cc)
   through vwifi before discovery, then run [wifi
   config](https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/config/wifi-scripts/files/sbin/wifi)
   on OpenWrt. Verify actual interfaces, BSSIDs and automatic channel selection after reboot.

## Evidence to require

- **Setup.** With no router radio, claim by cable. With one, scan for `wrenway-` plus the primary BSSID's last
  six lowercase hex digits. Check both [OWE transition
  paths](https://w1.fi/cgit/hostap/plain/tests/hwsim/test_owe.py) separately, including negotiated OWE on the
  capable client. Exercise [claim restrictions](../design/first-boot.md). Adopted APs stay silent until
  Activate. Then check one household name across all participating radios. Repeat with B adopted late.
- **Join and group.** Require [supplicant
  status](https://w1.fi/cgit/hostap/plain/wpa_supplicant/ctrl_iface.c?h=hostap_2_10) `COMPLETED`, expected
  BSSID and key management, plus [hostapd
  get_clients](https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/src/src/ap/ubus.c#L240-L280)
  showing the station associated and authorized. Reject a wrong password. Correlate the group decision with
  the actual uplink tag, DHCP subnet and allowed and denied traffic. Repeat after a group move. Report
  subnet-only separation when untagged.
- **Handover.** Scan, then request
  [roam](https://w1.fi/cgit/hostap/plain/wpa_supplicant/wpa_cli.c?h=hostap_2_10) A → B → A on the same
  station. Check target authorization, changed BSSID, retained address and policy while recording traffic
  gaps. Repeat to the router when present. Claim
  [802.11r](https://w1.fi/cgit/hostap/plain/tests/hwsim/test_ap_ft.py) only with negotiated FT and a
  successful FT exchange. Forced roaming says little about phone steering or RF timing. [vwifi synthesizes
  ACKs](https://github.com/Raizo62/vwifi/blob/c3822baaae468b7d5c50be78431f9ad8ec49cbeb/src/ckernelwifi.cc#L140-L165).
- **Recovery.** For Activate, rename and password changes, test signed-in management confirmation over the new
  Wi-Fi and separately let 90 seconds expire. Also restart the core with a change pending. Verify the old
  network works again, including setup and saved wizard state on failed activation. A lease, association or
  wired session alone cannot prove reconnection.

**If the relay fails**, extend the [wired chain](../../crates/behaviour/tests/behaviour/chain.rs),
[RADIUS](../../crates/behaviour/tests/behaviour/radius.rs) and [VLAN
tests](../../crates/behaviour/tests/behaviour/group_vlans.rs). Check adoption, tagged and untagged forwarding,
policy, offline retry, drift repair and rollback. Compare saved UCI with intended settings after reboot,
checking secrets privately. Where guest radios start, also check `wifi status` and [hostapd
`get_status`](https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/src/src/ap/ubus.c#L354-L382)
per BSS. Report saved, running and client-verified separately. Neither configuration nor wired traffic proves
beacon reception, wireless authentication, per-station VLAN placement, Wi-Fi recovery or roaming.
