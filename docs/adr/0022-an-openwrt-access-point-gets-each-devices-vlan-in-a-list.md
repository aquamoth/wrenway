# An OpenWrt access point gets each device's VLAN in a list

**Status: accepted** ([#434](https://github.com/aquamoth/wrenway/issues/434)), updated ([#445](https://github.com/aquamoth/wrenway/issues/445)), 2026-12-25.

The router's RADIUS server tells an access point which group VLAN a device belongs on. OpenWrt's own images come with `wpad-basic-mbedtls`, which has no RADIUS client, so an access point adopted as it came kept everyone on the untagged LAN, with weak separation, until the owner replaced that package by hand.

**The router hands an OpenWrt access point without a RADIUS client each known device's group VLAN in UCI `wifi-station` sections (hostapd's `wpa_psk_file`), sharing the household Wi-Fi password. A device not listed falls through to `wpa_passphrase` on Untrusted's VLAN.** Nothing is installed, and a firmware upgrade keeps it, since it is only settings. An access point that has the full `wpad` goes on asking RADIUS.

**Why `wifi-station` instead of `maclist` (#445):** #434 first used `maclist` (`accept_mac_file`) with `macfilter=allow` and `macaddr_acl=0`. OpenWrt's `hostapd.uc` (`bss_remove_file_fields`) reloads `wpa_psk_file` in place (`RELOAD_WPA_PSK`) without restarting the BSS, whereas a changed `accept_mac_file` tore down and restarted the BSS on every group change. Because `wpa_passphrase` remains configured with the same password, `RELOAD_WPA_PSK` keeps every unmoved station associated (both WPA2-PSK and 802.11r FT-PSK). After `netifd` reports the updated `wifi-station` sections live, the router deauthenticates only the moved station (`hostapd.<iface> del_client` with `ban_time: 0`), so it rejoins immediately on its new VLAN. Existing APs running #434's `maclist` setup have those options removed on the next Wi-Fi sync.

**The price:** nobody but the device that changed group drops. Adding or removing a whole access group (`wifi-vlan` / `vlan_file`) still restarts the BSS, as before.

Measured with OpenWrt 25.12.6 and its stock `wpad-basic-mbedtls` on a real 2.4 GHz radio (`channel=auto`, `ieee80211r=1`), one access point, Linux client:
- **Unmoved device** while another device changed group 6 times (2 moves while the unmoved client was in Untrusted, 4 while listed in `wpa_psk_file` in Visitors): **0.0 s drop** (281 of 281 pings at 10 Hz answered, 0 lost, zero `AP-STA-DISCONNECTED`, no BSS restart).
- **Moved device** (Untrusted ↔ Visitors, 4 moves): deauthenticated and completed the 4-way handshake on its new VLAN in **≤1 s**; had its new DHCP address and answered ping in **6 to 8 s** from the API write (~1 to 2 s after deauth).

(Before #445, with `maclist`, every move restarted the BSS: an iPhone took 3 seconds, an Android phone 5 to 6 and once 22, a Linux computer 1 to 11, and after four drops in two minutes the Android phone left for another network.)

## Considered options

- **Address list (`maclist` / `accept_mac_file`)**: shipped in #434 because #434 was first tried with WPA3 (`sae_password_file`), where `RELOAD_WPA_PSK` did not reload SAE passwords. Once WPA3 (#418) was set aside and WPA2-PSK shipped, `maclist` kept the full-BSS restart without the reason for it.
- **Install the full `wpad`:** nobody drops, but it replaces the package that runs the Wi-Fi, UCI's rollback can't undo it, and a firmware upgrade takes it away again.

## Consequences

- Each non-Untrusted group with at least one known device gets one `wifi-station` section (`ww_s<vid>`) carrying the household password and that group's hardware addresses across all radios.
- A copied hardware address gets the VLAN of the device it was copied from, as it does with RADIUS.
- WPA3 ([#418](https://github.com/aquamoth/wrenway/issues/418)) isn't served. If it is one day, `RELOAD_WPA_PSK` does not reload `sae_password_file` and kicks SAE stations, and WPA3's fast handover (`FT-SAE`) carries the old VLAN across access points.
