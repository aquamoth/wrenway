# One Wi-Fi code while each device keeps its own access group

Research for [issue #22](https://github.com/aquamoth/wrenway/issues/22). The question: how can a household's phones and computers join one network name with one shared code, and still each land in their own access group, for good, without anyone typing a complicated password or re-joining every few days?

The words follow `CONTEXT.md`: a new device lands in **Untrusted**, a person **promotes** it into another **access group**, and each access group is a VLAN on the access points. Sources are listed at the end and cited inline as [S1], [S2] and so on. Anything I could not confirm against a primary source is marked **[unverified]**.

## Summary

- **A device on one network name can be recognised by one of three things:** its MAC address, the key it joined with, or an 802.1X credential. Only the last two survive MAC randomisation.
- **MAC addresses are more stable than feared, but nobody guarantees them.** On default settings, Apple devices keep one fixed private address per network on WPA2 or stronger networks (iOS 18, macOS 15 and later) [S1], and Android keeps one persistent random address per network until a factory reset [S6]. The address changes when someone picks Apple's "Rotating" option (a new address every 2 weeks), resets network settings, or forgets the network and rejoins more than 24 hours later [S1]. It also changes when someone turns on Android's non-persistent developer option [S6], or Windows' daily address [unverified]. Anyone holding the phone can trigger each of these.
- **Per-device keys on one network name (PPSK) put a device's identity in its key, not its MAC.** hostapd tries every key in `wpa_psk_file` against the handshake and takes the VLAN from the key that matched [S9][S10][S11]. OpenWrt exposes this as `wifi-station` sections with a key, a VLAN and optional MACs [S13]. UniFi has PPSK on a local controller, WPA2 only [S15]. Omada has PPSK with or without RADIUS on its controller [S16][S17][S18].
- **WPA3 breaks per-device keys unless each key is bound to a MAC.** SAE can't tell which of several passwords a station used, so hostapd uses the last entry that matches the station's MAC or password identifier [S9]. OpenWrt therefore writes SAE entries with a MAC [S13], and UniFi offers PPSK only on WPA2 [S15]. Unbound per-device keys mean WPA2-Personal.
- **No access point can hand a device a new key over the air.** A device that joined with the shared code keeps that code until a person gives it another. The cheapest way is one QR scan: Android joins from a network QR code [S21], and iPhone cameras do the same [unverified, secondary sources only].
- **802.1X (WPA2/WPA3-Enterprise) gives the strongest identity, and its onboarding is too heavy for a household.** It needs a local RADIUS server and a CA certificate the phone trusts. Android requires server validation with a CA and a domain [S20]. On iPhone, a person downloads a profile and installs it in Settings within 8 minutes [S3]. Passpoint adds online sign-up machinery that the Wi-Fi Alliance has since deprecated [S22].
- **Moving a device is a disconnect.** hostapd fixes a station's VLAN when it associates. The appliance changes the key's VLAN, reloads the key file and kicks the station. The station reconnects by itself in a few seconds and gets a new address on the new VLAN [S9][S11][S14].
- **Everything here works offline.** hostapd, OpenWrt, a local UniFi Network server and a local Omada controller need no internet. The only cloud pieces are optional, such as third-party RADIUS services for Omada [S18].

**Recommendation:** one WPA2-Personal network name with per-device keys. The shared household code is one more key, mapped to Untrusted. Promotion issues a random key bound to the device's new access group and shows it as a QR code on the promoting phone. Details are in [section 8](#8-recommendation).

## 1. What can identify a device on one network name

| Anchor | Who chooses it | Survives MAC randomisation | What the person does once |
|---|---|---|---|
| MAC address | the device's OS, under the user's settings | only while the OS keeps the address | nothing |
| Pre-shared key (PPSK) | the appliance, at promotion | yes: the key matches whatever the MAC is | enters a new key (scans a QR) |
| 802.1X credential (certificate or user name and password) | the appliance's RADIUS server | yes | installs a profile, or fills in an EAP form |

The access point learns the VLAN at association, from a RADIUS reply (`Tunnel-Type=VLAN`, `Tunnel-Medium-Type=802`, `Tunnel-Private-Group-ID=<id>`) [S23][S9], from the `vlanid=` of the matching `wpa_psk_file` line [S10], or from the `vlanid=` of the matching `sae_password` entry [S9].

## 2. MAC randomisation today

| OS | Default on a new WPA2/WPA3-Personal network | Options | When the address changes on a known network |
|---|---|---|---|
| iOS 18, iPadOS 18, visionOS 2, watchOS 11 | **Fixed** private address per network [S1] | Off, Fixed, Rotating [S1] | Fixed: never, except after a network-settings reset, erasing the device, or forgetting the network and rejoining more than 24 h later [S1]. Rotating: every 2 weeks [S1]. |
| iOS 14–17, iPadOS 14–17 | private address per network (on/off) [S1] | on, off | after 6 weeks without joining; on reset or erase; on forget and rejoin more than 2 weeks later [S1] |
| macOS 15 Sequoia and later | Fixed, as on iOS 18 [S1] | Off, Fixed, Rotating [S1] | as iOS 18 |
| macOS 14 and earlier | not covered by Apple's page [unverified] | — | — |
| Android 10–11 | persistent random address per network [S6][S7] | per-network on/off on the Network details screen [S6] | persistent: only on factory reset. It stays the same across forget and re-add, because it is derived from the network profile [S6]. |
| Android 12 and later | persistent, as above [S6] | as above. A developer option switches all networks to non-persistent [S6]. | non-persistent: a new address when a connection starts, if the DHCP lease has expired and the device has been off the network for more than 4 hours, or if the address is more than 24 hours old [S6] |
| Windows 10 and 11 | not stated by Microsoft [unverified] | global and per-network "Random hardware addresses" [S8]. A "Change daily" choice appears only in secondary sources [unverified]. | not stated by Microsoft [unverified] |
| ChromeOS | not found in Google's own docs [unverified] | — | — |

Android also randomises non-persistently on open networks that have not hit a captive portal, but only when the vendor sets an overlay that is off by default [S6]. Apple's default is Rotating only on networks with weak or no security [S1]. A household network with WPA2 or stronger therefore gets stable addresses by default on both platforms.

MDM profiles can turn Apple's private address off per network [S1][S2], but a household has no MDM.

**What this means for MAC-based groups:** on default settings, the phones that matter keep one address per network name. The address changes only after something a person did to that phone: chose Rotating, reset network settings, forgot the network, turned on a developer option, or reset the phone. The owner can't rely on household members never doing any of these, and a child can do them on purpose. A MAC-only design fails safe, because the device lands back in Untrusted, but that is the failure the owner rejects.

## 3. Per-device keys on one network name

### hostapd (and so OpenWrt)

`wpa_psk_file` holds one key per line: an optional `keyid=`, `vlanid=` and `wps=` prefix, then a MAC address, then a passphrase or 64-hex PSK. The MAC `00:00:00:00:00:00` means "any station" [S10]. During the 4-way handshake hostapd walks through every key that matches the station (every wildcard key, plus keys bound to that MAC) and keeps the one whose MIC verifies. The VLAN comes with it [S11]. The source comment says it plainly: "WPA-PSK: iterate through possible PSKs and select the one matching the packet" [S11]. The file's lines are put at the head of the list as they are read, so later lines are tried first [S11]. `dynamic_vlan` covers VLAN assignment "based on WPA/WPA2 passphrase from wpa_psk_file or vlan_id parameter from sae_password" [S9].

hostapd reports the key's `keyid` when a station connects [S11]. So the appliance can tie each connection to a device record whatever MAC the device uses that day.

`reload_wpa_psk` rereads the key file without a restart, and disconnects any station whose key is no longer in it [S11]. A station whose key still exists but now has a different `vlanid` is **not** disconnected, so the appliance must kick it itself (section 6).

hostapd can also fetch the key from RADIUS (`wpa_psk_radius`, with `macaddr_acl=2`). The RADIUS server returns the key as `Tunnel-Password` [S9]. That lookup is keyed by the station's MAC, so it brings back the randomisation problem unless the RADIUS server matches keys the way hostapd does.

### WPA3-SAE

SAE derives its first message from the password, so the access point must know which password to use before the handshake. hostapd picks "the last matching (based on peer MAC address and identifier) entry" [S9]. With several entries that carry no MAC and no identifier, only one of them can work. `sae_track_password` tries the passwords one per attempt, which hostapd's documentation limits to "a small number (e.g., 2-3)". It "shows up as a potential attack to the STA" [S9].

SAE password identifiers would solve this. hostapd supports them, and since v2.12 it requires SAE H2E when they are used [S12]. I found no phone OS that lets a person type a password identifier [unverified].

OpenWrt writes each `wifi-station` into the SAE password file with its MAC, and writes `ff:ff:ff:ff:ff:ff` for a station whose MAC is left as `00:00:00:00:00:00` [S13]. Per-device keys on WPA3 are therefore MAC-bound, and MAC-bound keys bring back the randomisation problem. In WPA2/WPA3 mixed mode, a WPA2 station uses the multi-key file and a WPA3 station gets only the SAE entries. Whether a phone that fails SAE falls back to WPA2 by itself is **[unverified]**.

### OpenWrt configuration

OpenWrt's wifi scripts accept `config wifi-station` sections with `mac` (a list, default `00:00:00:00:00:00`), `key` and `vid`, and turn them into `wpa_psk_file` lines (`vlanid=<vid> <mac> <key>`) and SAE password lines (`<key>|mac=<mac>|vlanid=<vid>`) [S13]. `wifi-vlan` sections name the VLANs, and `dynamic_vlan` is exposed as 0, 1 or 2 [S13]. `ppsk` means "Lookup PSK2 Keys up via a Radius server" [S13]. It is the RADIUS variant, not the local file. The legacy shell script (`hostapd.sh`) handles the same `vid` and `wpa_psk_file` options [S13]. I read the current OpenWrt source, not a release. Which release first shipped `wifi-station` is **[unverified]**.

### UniFi

UniFi's help article describes PPSK and RADIUS-assigned VLANs as the two ways to segment one SSID dynamically. PPSK is "WPA2 only" and does not work on 6 GHz. The setup creates a VLAN first, then one password per VLAN under Settings > WiFi [S15]. I read this article only through a search engine's extract, because help.ui.com refused automated fetches. The key limit, whether a key can be bound to a device, and the minimum versions are **[unverified]**. UniFi Network can run on a local console or a self-hosted server, as noted in the [switch and AP status research](https://github.com/aquamoth/wrenway/blob/research/switch-and-ap-status/docs/research/switch-and-ap-status.md).

### Omada

- **PPSK without RADIUS** (controller 6.1 and later, on access points that support it) binds "a passphrase, VLANs, and the device's MAC address(es)". The MAC is optional: "If you enter the MAC address for a PPSK, then only specific clients can use the passphrase" [S16][S17].
- **PPSK with RADIUS** is "based on WPA-Personal encryption and MAC-based authentication". The access point sends the client's MAC as the RADIUS user and the key as `Tunnel-Password`, and the server returns the VLAN [S17][S18]. One SSID holds at most 128 entries [S18]. The controller has a built-in RADIUS server for the bound-MAC case [S18].
- **On 6 GHz**, PPSK needs WPA3, controller 6.2.10 and Wi-Fi 7 access points. In the unbound-MAC flow the controller binds the client's MAC to its key after the first successful authentication [S19]. Omada's own troubleshooting advice for that flow is to turn off MAC randomisation on the client [S19].
- The maximum number of keys without RADIUS, and WPA3 outside 6 GHz, are **[unverified]**.

## 4. Enterprise 802.1X

How companies with BYOD do it: WPA2/WPA3-Enterprise, a RADIUS server, and a credential per user or per device (EAP-TLS with a client certificate, or PEAP/TTLS with a user name and password). The RADIUS server returns the VLAN with RFC 3580 attributes [S23], and hostapd applies them with `dynamic_vlan` [S9]. hostapd can itself be the RADIUS and EAP server [S9]. That makes this fully local and offline.

What a household member must do once:

- **iPhone or iPad:** open a downloaded profile, go to Settings, tap "Profile Downloaded", tap Install and follow the prompts, all within 8 minutes of the download [S3]. An EAP-TLS profile carries the identity certificate. A PEAP/TTLS profile can carry the user name and password, or prompt for them [S4][S5].
- **Android:** no profile format. The person fills in the EAP method, CA certificate, domain, identity and password in Settings. The platform skips server validation when no CA is set, calling such a connection "not secure" [S20]. For networks an app suggests, validation needs a CA and a domain or subject match [S20]. Whether Settings still offers "Do not validate" is **[unverified]**. Trust-on-first-use of the server's CA (API 33) needs the user's approval [S20].
- **The appliance has no public name and no publicly trusted certificate**, so the person must trust the appliance's own CA on every device. This is the same problem as in the passkeys research (`research/passkeys-on-a-nameless-appliance`).

**Passpoint** suits operators, not households. Android's R1 provisioning downloads a profile file over HTTPS from a web page in Chrome [S22]. The Wi-Fi Alliance deprecated R2 online sign-up on 30 June 2023 [S22]. On Apple devices, Passpoint profiles are a device-management setting [S2].

Identity under 802.1X is stable and independent of the MAC, and the security is the best on offer. The cost is onboarding that a household member can't be expected to do unaided, and certificate handling that the owner must get right.

## 5. Getting a new key onto a device

- **QR code.** Android 10 and later join a network by scanning its QR code (Wi-Fi Easy Connect, "Initiator-Enrollee: Join a network by scanning the network QR code") [S21]. Android carries PSK credentials for WPA2 and SAE credentials for WPA3 [S21]. The iPhone Camera app offers to join a network from a `WIFI:` QR code, and iOS 18's Passwords app shows one for a known network [unverified: secondary sources only]. I could not reach the Wi-Fi Alliance text that defines the `WIFI:` URI [unverified].
- **Typing.** A key the appliance generates can be long and still easy to read, for example four words. That suits laptops without a camera.
- **Configuration profile.** iOS and macOS can also take a Wi-Fi payload with the key, installed as in section 4 [S2][S3]. It takes more taps than a QR scan.
- **An app.** Android apps can suggest networks with their own credentials (`WifiNetworkSuggestion`) [S25]. That needs a Wrenway app on the phone, which is out of scope here.

Whether scanning a QR code for an already saved network name replaces that network's saved key, on iOS and on Android, is **[unverified]**. It decides whether promotion is "scan once" or "forget the network, then scan". It is the first thing to test on real phones.

## 6. Moving a device to another access group

hostapd sets a station's VLAN when it associates. Neither the `wpa_psk_file` nor the SAE path re-assigns it in place.

1. The appliance rewrites the device's key line with the new `vlanid` and runs `reload_wpa_psk` [S11].
2. The appliance disconnects the station: `hostapd_cli deauthenticate` [S11], or OpenWrt's ubus `del_client` with a reason code and an optional ban time [S14].
3. The device reconnects by itself with the same key, lands on the new VLAN, and gets a new DHCP lease there.

What the person sees: Wi-Fi drops for a few seconds and comes back. Apps reconnect. Open connections break, because the device's IP address changes.

With 802.1X the equivalent is an RFC 5176 Disconnect-Request to hostapd's DAS port. The device re-authenticates and RADIUS returns the new VLAN [S24][S9]. RFC 5176 describes CoA as "typically" used "to change data filters" [S24]. I found no hostapd support for changing a VLAN by CoA [unverified].

Promotion with per-device keys is one step more: the device first gets its own key (section 5). The QR it scans already maps to the new group, so the join itself is the move.

## 7. Offline

- hostapd, `wpa_psk_file`, `sae_password_file`, the built-in EAP/RADIUS server and DAS are all local [S9].
- OpenWrt generates its key files locally from UCI [S13].
- A local UniFi Network server and a local Omada controller manage PPSK without the internet. Omada's built-in RADIUS covers PPSK with bound MACs [S18]. Cloud RADIUS services that Omada integrates with are optional, and one of them does not support CoA [S18].
- QR codes, profiles and typed keys need no internet. Passpoint R1 provisioning needs a web server, which the appliance could host, and Chrome on Android [S22].

## 8. Comparison and recommendation

| Option | What a household member does | Identity stability | Security | Works on |
|---|---|---|---|---|
| A. One shared code, VLAN by MAC | nothing | breaks when the device's MAC changes (section 2) | one WPA2/WPA3 key known to everyone. Group membership can be spoofed by copying a MAC. | hostapd (MAC-bound key lines, or RADIUS MAC lookup), UniFi and Omada RADIUS |
| B. Shared code for Untrusted, per-device key at promotion | scans one QR code once (types it on a laptop) | stable: the key is the identity | WPA2-Personal. Each device has its own random key. A leaked shared code only reaches Untrusted. | hostapd/OpenWrt, UniFi (WPA2), Omada |
| C. 802.1X | installs a profile (Apple) or fills in an EAP form (Android) once, and trusts a CA | stable | best: WPA2/WPA3-Enterprise, per-device credentials, revocable | hostapd/OpenWrt, UniFi, Omada with RADIUS |
| D. Per-device keys on WPA3 | as B | MAC-bound, so as fragile as A | WPA3-SAE | hostapd/OpenWrt only with MAC binding |

On security: with a single WPA2 key, anyone who knows the key and captures another device's 4-way handshake can derive that device's session keys. With per-device keys, a device's session keys come from its own key [S11]. Option B therefore protects household traffic from people who only know the shared code. That is my reading of the key derivation, not a vendor claim. Random generated keys also make offline guessing of a promoted device's key impractical. The shared code can stay easy to say out loud, because it only opens Untrusted.

**Recommendation: option B.**

- **One network name, WPA2-Personal, with a `wpa_psk_file`.** The shared household code is a wildcard line with `vlanid=` set to Untrusted's VLAN.
- **Promotion issues a key.** When a person promotes a device from their phone, the appliance generates a random key, writes it as a new line with `keyid=<device>` and `vlanid=<group>`, and shows it on the promoting phone as a Wi-Fi QR code for the same network name. The device scans it once. Laptops can type the key instead.
- **Promotion takes effect at once.** Until the device has scanned the QR, the appliance can also bind the device's current MAC to the shared code with the group's VLAN. hostapd tries MAC-specific lines too, and tries later lines first, so the MAC line goes after the wildcard line [S10][S11]. That way promotion takes effect at once, and the key makes it permanent.
- **Moving a device later** rewrites its line's `vlanid`, reloads the file and kicks the station (section 6). The person scans nothing.
- **The device record holds the key, not the MAC.** hostapd's `keyid` on connect tells the appliance which device it is [S11]. A device that forgets the network and rejoins with the shared code lands in Untrusted, which is safe, and can be promoted again.
- **Devices that can't scan or type** (TVs, printers, sensors) use MAC binding (option A). Such devices usually keep their hardware address [unverified].
- **WPA3 waits** until phones support SAE password identifiers, or until access points do key matching for SAE. 802.1X stays a possible later extra for owners who want Enterprise security.

The same design maps onto UniFi PPSK (one key per VLAN, so per device only if each device gets its own VLAN [unverified: whether several keys can share one VLAN]) and onto Omada PPSK without RADIUS. Both are WPA2-Personal there too.

## Not verified

- Windows' default and its "Change daily" option. Microsoft's page shows only on/off switches [S8].
- ChromeOS randomisation behaviour. No Google primary source was found.
- The iPhone Camera joining from a `WIFI:` QR code, and the Wi-Fi Alliance definition of that URI (secondary sources only).
- Whether scanning a QR code for a saved network name replaces its key on iOS and Android.
- Whether a phone falls back from WPA3 to WPA2 when SAE fails in mixed mode.
- Any phone OS UI for SAE password identifiers.
- UniFi details beyond "WPA2 only, not 6 GHz" (read through a search extract, because help.ui.com blocked fetches).
- Omada's key limit without RADIUS, and WPA3 outside 6 GHz.
- The OpenWrt release that first shipped `wifi-station`. I read the current source.
- hostapd behaviour was read from source, not tested: the key trial order, `keyid` on connect, and `reload_wpa_psk` leaving VLAN-changed stations connected.

## Sources

- [S1] Apple Support, "Use private Wi-Fi addresses on Apple devices", <https://support.apple.com/en-us/102509>
- [S2] Apple Platform Deployment, "Wi-Fi device management settings", <https://support.apple.com/guide/deployment/wi-fi-settings-dep168e876c9/web>
- [S3] Apple Support, "Install a configuration profile on iPhone or iPad", <https://support.apple.com/en-us/102400>
- [S4] Apple Platform Deployment, "EAP settings", <https://support.apple.com/guide/deployment/eap-settings-dep5d180f86a/web>
- [S5] Apple Platform Deployment, "Connect to 802.1X networks", <https://support.apple.com/guide/deployment/connect-to-8021x-networks-depabc994b84/web>
- [S6] Android Open Source Project, "MAC randomization behavior", <https://source.android.com/docs/core/connect/wifi-mac-randomization-behavior>
- [S7] Android Open Source Project, "Implement MAC randomization", <https://source.android.com/docs/core/connect/wifi-mac-randomization>
- [S8] Microsoft Support, "How to use random hardware addresses in Windows", <https://support.microsoft.com/en-us/windows/how-to-use-random-hardware-addresses-in-windows-ac58de34-35fc-31ff-c650-823fc48eb1bc>
- [S9] hostapd, `hostapd/hostapd.conf` (sections `wpa_psk_file`, `wpa_psk_radius`, `sae_password`, `sae_password_file`, `sae_track_password`, `dynamic_vlan`, `radius_das_port`), hostap commit `6d3d778`, <https://git.w1.fi/cgit/hostap/tree/hostapd/hostapd.conf>
- [S10] hostapd, `hostapd/hostapd.wpa_psk`, same commit, <https://git.w1.fi/cgit/hostap/tree/hostapd/hostapd.wpa_psk>
- [S11] hostapd source, same commit: `src/ap/wpa_auth.c` (PSK trial loop), `src/ap/ap_config.c` (`hostapd_get_psk`, `hostapd_config_read_wpa_psk`), `hostapd/ctrl_iface.c` (`reload_wpa_psk`, mismatch kick), `hostapd/hostapd_cli.c` (`deauthenticate`, `reload_wpa_psk`), `src/ap/sta_info.c` (`keyid=` on connect), <https://git.w1.fi/cgit/hostap/tree/>
- [S12] hostapd, `hostapd/ChangeLog`, v2.12 (2026-08-07), <https://git.w1.fi/cgit/hostap/tree/hostapd/ChangeLog>
- [S13] OpenWrt, `package/network/config/wifi-scripts` (`files-ucode/usr/share/ucode/wifi/ap.uc`, `files-ucode/usr/share/schema/wireless.wifi-station.json`, `wireless.wifi-iface.json`, `files/lib/netifd/hostapd.sh`), commit `dd72c4c`, <https://github.com/openwrt/openwrt/tree/dd72c4c198330e208c2357625693a03996cae741/package/network/config/wifi-scripts>
- [S14] OpenWrt, hostapd ubus support (`del_client` with `reason`, `deauth`, `ban_time`), `package/network/services/hostapd/src/src/ap/ubus.c`, same commit, <https://github.com/openwrt/openwrt/blob/dd72c4c198330e208c2357625693a03996cae741/package/network/services/hostapd/src/src/ap/ubus.c>
- [S15] Ubiquiti Help Center, PPSK and RADIUS-assigned VLAN article, <https://help.ui.com/hc/en-us/articles/29887064407319> (read through a search extract only)
- [S16] TP-Link Omada, "How to Configure PPSK Without RADIUS Using PPSK Profile on Omada Controller v6.1", <https://support.omadanetworks.com/en/document/113988/>
- [S17] TP-Link Omada, "PPSK Configuration Guide", <https://support.omadanetworks.com/en/document/13106/>
- [S18] TP-Link Omada, PPSK with RADIUS configuration, <https://support.omadanetworks.com/en/document/13178/>
- [S19] TP-Link Omada, 6 GHz PPSK, <https://support.omadanetworks.com/en/document/119062/>
- [S20] Android Developers, `WifiEnterpriseConfig`, <https://developer.android.com/reference/android/net/wifi/WifiEnterpriseConfig>
- [S21] Android Open Source Project, "Wi-Fi Easy Connect", <https://source.android.com/docs/core/connect/wifi-easy-connect>
- [S22] Android Open Source Project, "Passpoint (Hotspot 2.0)", <https://source.android.com/devices/tech/connect/wifi-passpoint>
- [S23] RFC 3580, "IEEE 802.1X RADIUS Usage Guidelines", §3.31, <https://www.rfc-editor.org/rfc/rfc3580>
- [S24] RFC 5176, "Dynamic Authorization Extensions to RADIUS", <https://www.rfc-editor.org/rfc/rfc5176>
- [S25] Android Developers, `WifiNetworkSuggestion.Builder`, <https://developer.android.com/reference/android/net/wifi/WifiNetworkSuggestion.Builder>
