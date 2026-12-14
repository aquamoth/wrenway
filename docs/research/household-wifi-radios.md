# One household Wi-Fi across Debian and OpenWrt

[#233](https://github.com/aquamoth/wrenway/issues/233) · [Owner decisions](https://github.com/aquamoth/wrenway/issues/231) · Source review, no radio trial.

**Use one shared password. Check separation per radio and fast transition (FT) per pair of radios.** A radio can do fast transition without being able to assign a group VLAN. A device can therefore keep its access group and lose strong separation when it roams.

## What to ship and detect

| Platform | What the build permits |
| --- | --- |
| Debian 13 | The [image](../../image/mkosi.conf) and [shared package list](../../image/mkosi.conf.d/packages.conf) lack hostapd. Include [trixie hostapd](https://packages.debian.org/trixie/hostapd) (reviewed 2:2.10-24+deb13u1), regulatory data and supported firmware. Its [Linux build](https://sources.debian.org/src/wpa/2%3A2.10-24/debian/config/hostapd/linux/) enables nl80211, ACS, OWE, SAE, FT, WNM, RADIUS and full dynamic VLANs. |
| OpenWrt 25.12.6 | The [x86-64 manifest](https://downloads.openwrt.org/releases/25.12.6/targets/x86/64/openwrt-25.12.6-x86-64.manifest) has no AP daemon. [Filogic](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/openwrt-25.12.6-mediatek-filogic.manifest) has `wpad-basic-mbedtls` 2025.08.26~ca266cc2-r6. [Basic] supports PSK and 802.11r but disables RADIUS and WNM. For RADIUS use [full] `wpad-mbedtls` or `hostapd-mbedtls` (AP only). [Build variants] also include OpenSSL and wolfSSL equivalents. |

**Package decision.** Prefer full in the lab image. Adopt capable basic builds with visible subnet-only separation. Replacing conflicting providers during adoption falls outside [UCI rollback](../../crates/core/src/adoption/openwrt/mod.rs). Automatic replacement needs an owner decision and a tested way back. [LuCI feature flags] expose ACS, FT, SAE and OWE, but cannot certify RADIUS or VLAN delivery.

## First boot and automatic settings

The [Debian HAL](../../crates/debian-hal/src/interfaces.rs) excludes Wi-Fi from Ethernet discovery. Add separate [wiphy discovery] in the HAL and include local radios in [Wi-Fi availability](../../crates/core/src/engine/heard.rs). Check AP mode, rfkill state, channels permitting AP operation, simultaneous AP count and address constraints. Verify actual startup. A single-BSS radio may serve the household later.

* Pick the primary capable built-in radio by stable device path and permanent address. Preserve that choice across reboot and revert. Name the visible network `wrenway-` plus the last six lowercase hex digits of its BSSID. Verify it after start. Give the second BSS a distinct driver-valid address.
* Run a visible open BSS and hidden OWE BSS with a different SSID, required protected management frames (PMF) and reciprocal `owe_transition_ifname` references on the setup LAN. [hostapd options] and the [upstream transition test] show the pairing. [OWE] encrypts the link without authenticating either party. Legacy connections are cleartext. Preserve [claim and takeover](../design/first-boot.md#claim-and-lockdown). If no complete pair works, use cable.
* Respect the effective regulatory domain. Prefer 2.4 GHz at 20 MHz for setup, non-DFS channels during the 90-second handover, and supported widths per band thereafter. Use [survey ACS] where available, otherwise pick an allowed channel deterministically. [OpenWrt auto] may pick the lowest channel. Report the actual result. Leave adopted radios silent until Activate. On expiry restore the setup pair and wizard.

## Household service and placement

Apply the exact [name and password](../../crates/core/src/state/wifi.rs) to each local and adopted BSS. Leave reported settings to the owner. For 2.4/5 GHz, WPA2-Personal with CCMP (`psk2`) is the compatibility baseline. Prefer WPA2/WPA3 transition (`sae-mixed`, PMF required for SAE) where interoperable. Use SAE with required PMF and hash-to-element on 6 GHz. [OpenWrt encryption] and [AP generator] show the band-specific conversion.

1. **Strong between groups.** Require working AP_VLAN interfaces or equivalent offload and group VLANs end to end. Use the shared passphrase locally and `macaddr_acl=2`, `dynamic_vlan=2` for placement. With [default ucode] set [`auth_server` and `auth_secret`][authentication server list and secret] and leave `ppsk` off. [AP generator] emits MAC authentication separately from password verification. The existing [FreeRADIUS renderer](../../crates/debian-hal/src/render/radius.rs) returns [RFC 3580 tunnel attributes]. Register the local daemon as a RADIUS client too. [Current derivation](../../crates/core/src/derive/radius.rs) lists only trusted external infrastructure. Unknown devices get Untrusted after Activate. MAC identity remains spoofable.
2. Allow only group VLAN IDs in the VLAN map. Exclude Infrastructure. [Required mode][Debian ACL] rejects absent or unmapped VLANs, including current untagged exceptions such as recovery. Handle recovery separately. On OpenWrt map each [wifi-vlan] by interface, short name, VID and network to a bridge on the tagged uplink. [netifd owns bridging]. On Debian map each [hostapd VLAN interface] to the [existing LAN bridge](../../crates/debian-hal/src/render/networkd.rs) and enforce its group as the sole untagged PVID before admitting traffic. Test against unintended default LAN membership.
3. **Weak fallback.** Deliberately bridge a radio lacking assignment to the untagged LAN. Use [group DHCP](../../crates/core/src/derive/dhcp.rs) and recheck [host routes](../../crates/debian-hal/src/host_routes.rs) when roaming between tagged and untagged paths. [Router rules](../../crates/debian-hal/src/render/nftables.rs) cover traffic crossing the box. Direct peers can bypass them. Even a group VLAN alone cannot isolate Visitors from each other. Test same-radio, cross-radio and wired peers. Never downgrade on a RADIUS timeout.

## Moves and roaming

Update policy and RADIUS first. Extend [moves](../../crates/core/src/moves.rs) to cover local radios and VLAN-only changes. Deauthenticate the device on the serving BSS via hostapd or [OpenWrt ubus] `del_client`. [RADIUS Disconnect](../../crates/debian-hal/src/radius_disconnect.rs) needs a proven listener. The [AP generator] combines DAS client and secret only in the EAP branch.

**An immediate rejoin can reuse the old VLAN.** Both [Debian ACL] and [OpenWrt ACL] cache replies for 30 seconds per BSS. [Disconnect] removes session keys without clearing that cache. Guard the old path, invalidate stale decisions or wait out their lifetime across candidate radios, then reauthenticate. Keep the move pending until fresh placement and addressing agree. DHCP renewal alone cannot change a wireless VLAN.

For compatible PSK pairs advertise WPA-PSK alongside FT-PSK. Set [one mobility domain][hostapd options], unique NAS identifiers, over-the-air FT (`ft_over_ds=0`) and `ft_psk_generate_local=1`. [Local FT] reads the target station's VLAN. [MAC authentication] can still cost a RADIUS round trip. FT-SAE needs coordinated key holders. Enable it only once key exchange and correct placement after moves are proven. Otherwise allow ordinary reassociation. Populate 802.11k neighbour reports and offer 802.11v transition suggestions where supported. [The device decides] when to roam.

## What counts as evidence

* **Saved** means desired files or UCI read back. Compare secrets privately. [GET_CONFIG] reports key management and ciphers but can expose keys. Verify the password by joining. [Wi-Fi status](../../crates/core/src/derive/wifi.rs) currently lists trusted access points regardless of live radio state.
* **Running** requires [hostapd STATUS and STA] or permitted [OpenWrt ubus] `get_status` and `get_clients`. Check BSSID, SSID, channel, authorization and available signal. Probe grants first. [LuCI base] and [network ACLs] offer `getWirelessDevices`, `iwinfo.assoclist` and `del_client` without guaranteeing those hostapd reads. Missing access means unknown.
* **Verified placement** needs per-device evidence. Debian STA exposes `vlan_id`. OpenWrt's authorization event can include VLAN. Its client list omits it. Replace [historical RADIUS inference](../../crates/core/src/wiring.rs) with current attachment evidence. Test tagged traffic, lease and reachability before and after a rapid move and a mixed-capability roam. Verify negotiated FT and measure interruption. A wired substitute proves neither wireless join nor handover. Only signed-in management under the new settings confirms the change.

[Basic]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/files/hostapd-basic.config
[full]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/files/hostapd-full.config
[Build variants]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/Makefile
[LuCI feature flags]: https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/root/usr/share/rpcd/ucode/luci#L223-L268
[wiphy discovery]: https://docs.kernel.org/6.12/driver-api/80211/cfg80211.html
[hostapd options]: https://w1.fi/cgit/hostap/tree/hostapd/hostapd.conf?h=hostap_2_10
[upstream transition test]: https://w1.fi/cgit/hostap/tree/tests/hwsim/test_owe.py?h=hostap_2_10#n186
[OWE]: https://source.android.com/docs/core/connect/wifi-wpa3-owe
[survey ACS]: https://wireless.docs.kernel.org/en/latest/en/users/documentation/acs.html
[OpenWrt auto]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/config/wifi-scripts/files-ucode/usr/share/schema/wireless.wifi-device.json#L102-L130
[OpenWrt encryption]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/config/wifi-scripts/files-ucode/usr/share/ucode/wifi/iface.uc
[AP generator]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/config/wifi-scripts/files-ucode/usr/share/ucode/wifi/ap.uc
[default ucode]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/config/wifi-scripts/Config.in
[authentication server list and secret]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/config/wifi-scripts/files-ucode/usr/share/schema/wireless.wifi-iface.json#L137-L164
[RFC 3580 tunnel attributes]: https://www.rfc-editor.org/rfc/rfc3580.html#section-3.31
[wifi-vlan]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/config/wifi-scripts/files-ucode/usr/share/schema/wireless.wifi-vlan.json
[netifd owns bridging]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/patches/710-vlan_no_bridge.patch
[hostapd VLAN interface]: https://w1.fi/cgit/hostap/tree/src/ap/vlan_full.c?h=hostap_2_10#n420
[OpenWrt ubus]: https://github.com/openwrt/openwrt/blob/v25.12.6/package/network/services/hostapd/src/src/ap/ubus.c
[Debian ACL]: https://w1.fi/cgit/hostap/tree/src/ap/ieee802_11_auth.c?h=hostap_2_10#n27
[OpenWrt ACL]: https://w1.fi/cgit/hostap/tree/src/ap/ieee802_11_auth.c?id=ca266cc24d8705eb1a2a0857ad326e48b1408b20#n29
[Disconnect]: https://w1.fi/cgit/hostap/tree/src/ap/hostapd.c?h=hostap_2_10#n980
[Local FT]: https://w1.fi/cgit/hostap/tree/src/ap/wpa_auth_ft.c?h=hostap_2_10#n2905
[MAC authentication]: https://w1.fi/cgit/hostap/tree/src/ap/ieee802_11.c?h=hostap_2_10#n3721
[The device decides]: https://w1.fi/cgit/hostap/tree/wpa_supplicant/events.c?h=hostap_2_10#n1865
[GET_CONFIG]: https://w1.fi/cgit/hostap/tree/hostapd/ctrl_iface.c?h=hostap_2_10#n1193
[hostapd STATUS and STA]: https://w1.fi/cgit/hostap/tree/src/ap/ctrl_iface_ap.c?h=hostap_2_10
[LuCI base]: https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-base/root/usr/share/rpcd/acl.d/luci-base.json
[network ACLs]: https://github.com/openwrt/luci/blob/75a306df84a020c57a631ef5b4c02ace56d93387/modules/luci-mod-network/root/usr/share/rpcd/acl.d/luci-mod-network.json
