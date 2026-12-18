# The NWA50AX PRO's standalone firmware: channels and features

Research for [#240](https://github.com/aquamoth/wrenway/issues/240), part of the map [#239](https://github.com/aquamoth/wrenway/issues/239). Reading only: Zyxel's own documents for the current standalone firmware, V7.12(ACGE.1)C0, plus RFCs. No unit was contacted. Questions only the unit can answer are listed at the end for the capture task, [#241](https://github.com/aquamoth/wrenway/issues/241).

Marks: **[U]** unconfirmed, the documents don't settle it. **[I]** an inference from the documents, not a statement in them.

## Answer in short

- **The CLI over SSH is the channel to use.** It is documented in a published CLI reference [CLI]. A change takes effect at once in the running configuration and is lost on restart until `write` saves it [CLI §2.8, §23.4]. So **apply and save are separate steps**. There is no timed confirm or automatic rollback. A restart, including a power cut, is the only revert.
- **The web UI saves on every Apply or OK** [UG §18.2]. It has no separate save step. How it talks to the unit isn't documented.
- **The configuration file is the same CLI commands as text** [CLI §23.2]. It can be downloaded and uploaded over FTP or the web UI, and applied without a restart.
- **No SNMP on this model.** The datasheet says "SNMP: No" [DS]. The user guide has no SNMP screen [UG]. The shared CLI guide has an SNMP chapter, but says to check each model [CLI §20.5].
- **No per-device VLAN from RADIUS on a PSK network.** The NWA50AX PRO has "Security Profile Radius Settings: No" and "Enterprise Authentication Settings: No" [UG Table 2]. The datasheet says "Authentication: No" [DS]. The CLI guide says a security profile can't have both a pre-shared key and a RADIUS server [CLI §4.7, §4.8]. No command sets a VLAN from a RADIUS answer.
- **802.11r is listed for the model** [UG Table 2] [DS], with `dot11r activate` on the security profile [CLI Table 49]. Nothing in the documents limits it to Enterprise, and nothing confirms it on PSK. **[U]**
- **First sign-in:** the user picks Standalone or Cloud, then must set a new password and sign in again, then sees the setup wizard [UG §4.2]. A factory unit broadcasts a temporary open (OWE) network named `Zyxel-xxxx` until setup is done or for 2 hours [UG §4.2, §7.2.3].
- **Standalone versus Nebula:** standalone is the default. The CLI shows NCC discovery and Nebula status. Leaving Nebula means unregistering and a factory reset [UG §2.2].
- **Siblings on the same firmware (V7.12):** NWA50AX, NWA55AXE, NWA90AX, NWA55AX PRO, NWA90AX PRO, NWA55AX PTP, NWA110AX, NWA210AX, NWA220AX-6E, WAX300H, WAX510D, WAX610D, WAX620D-6E, WAX630S, WAX640S-6E, WAX650S, WAX655E [RN712P1].

## Channels

### CLI (SSH and serial console)

- **Access.** SSH, or the 4-pin serial console at 115200 8N1 [CLI §2.2] [UG Table 2]. SSH listens on port 22 by default. The user guide says the unit uses SSH version 2 only [UG Table 103]. The CLI guide still lists versions 1 and 2 [CLI §20.3.1]. Whether SSH is on at factory settings isn't stated. **[U]**
- **Modes.** User (`Router>`), privilege (`enable`, no password), configuration (`configure terminal`), and sub-command modes per object, for example `wlan-ssid-profile <name>` [CLI §2.5, §3.1]. Partial commands are not accepted, only completed with Tab [CLI §2.6.3].
- **Running versus saved.** "The Zyxel Device immediately uses configuration changes made via commands, but if you do not use the `write` command, the changes will be lost when the Zyxel Device restarts" [CLI Table 89]. `copy running-config startup-config` does the same [CLI Table 89]. `show running-config` shows the configuration in use [CLI Table 89].
- **No confirm window.** The documents describe no timer, no commit-confirm and no automatic revert [CLI ch. 23, ch. 25]. The `rollback` option of `apply` is about errors in a file, not a timer (see below).
- **A possible dead man's switch [I][U].** `schedule-reboot` sets a reboot at a time of day on chosen weekdays [CLI §25.3]. Set in the running configuration and not saved, it would reboot the unit back to the saved configuration unless cancelled. Zyxel doesn't document it for this. It depends on the unit's clock and has minute granularity. It needs testing on the unit.
- **The commands that matter for adoption** (all in configuration mode, all from [CLI]):
  - management address: `manager ap vlan ip address {<address> <mask> | dhcp}`, `manager ap vlan ip gateway`, `manager ap vlan ip dns` [§4.1, Table 32];
  - management VLAN: `manager ap vlan vlan-id <1..4094> {tag | untag}`, read back with `show manager vlan` [§7.2, §7.3.1];
  - admin password: `username admin password <password> user-type admin` [Table 38];
  - Wi-Fi: `wlan-ssid-profile` (`ssid`, `vlan-id`, `security`, `band`, `hide`, `dot11k-v activate`) [Table 47], `wlan-security-profile` (`mode`, `wpa-psk`, `dot11r activate`, `dot11w`) [Table 49], and `wlan slot1|slot2` with `ssid profile <1..8> <name>` [§12.3.2];
  - services: `ip ssh server`, `ip http server`, `ip http secure-server`, `ip ftp server` [§20.2–20.4];
  - Nebula: `netconf inactivate`, `show netconf status`, `show nebula cloud status`, `show nebula claim status` [§9.2];
  - status: `show version` (model and firmware), `show mac`, `show serial-number`, `show wireless-hal station info`, `show wireless-hal current channel`, `show wlan slot1 detail` [ch. 5, Table 42];
  - reset: `apply /conf/system-default.conf` [Table 89]; restore the factory password from the label with `username admin use-unique-default-password user-type admin` [§4.6].
- **Zyxel's warnings.** "It is recommended you use the Web Configurator" [CLI preface]. "Do not use commands not documented in this guide" [CLI preface]. "Some commands or command options in this guide may not be available in your product" [CLI preface]. The guide covers NWA, IAP, WAX and WBE models together, so each command must be checked on the unit before a driver relies on it.

### Configuration file

- Settings are stored "as a series of commands in a configuration file" and can be edited in a text editor [CLI §2.1.1].
- Files: `system-default.conf` (factory), `startup-config.conf` (saved), `lastgood.conf` (the last startup configuration that loaded without error), `startup-config-bad.conf` (kept when the startup configuration fails) [CLI §23.2.3]. At boot the unit tries startup, then lastgood, then system-default [CLI §23.2.4]. The dashboard's **Boot Status** says which one it used [UG Table 32].
- **Applying a `.conf` file resets to defaults first, then runs the file.** Anything the file leaves out goes back to the factory value [CLI §23.2, Table 86]. A `.zysh` shell script runs only its own commands and changes nothing else [CLI Table 86]. Both need `write` afterwards [CLI Table 89].
- `apply /conf/<file>.conf [ignore-error] [rollback]` applies without a restart. With `rollback`, an error in the file makes the unit go back to the last applied file [CLI §23.2.2, Table 89].
- **Transfer.** Over FTP, in the `/conf` directory, with the admin account. An upload answers `226 Post action ok!!` [CLI §4.15, §23.6]. In the web UI under Maintenance > File Manager > Configuration File [UG §18.2]. A file can only be uploaded with the unit's current Sensitive Data Protection key, if one is set [CLI §23.2.5].
- Passwords are stored encrypted by default [CLI §23.2.5]. The CLI accepts `username <name> encrypted-password <ciphertext>`, noted as used "for GUI apply" [CLI Table 38].

### Web UI

- HTTP on 80 and HTTPS on 443 [CLI Table 74]. The user guide recommends it [UG §2.1.1].
- **Apply saves.** "The Zyxel Device applies configuration changes made in the Web Configurator to the configuration file when you click Apply or OK. It applies configuration changes made through CLI commands when you use the `write` command" [UG Table 109].
- How the pages talk to the unit (forms, JSON or CGI) isn't documented. **[U]** The V7.12 Patch 1 release note fixes flaws in two CGI programs, `export-cgi` and `social_login.cgi` [RN712P1]. That shows CGI exists, not how the pages use it.
- After the setup wizard has run, the Add and Remove buttons of the security profile list are not available [UG Table 77]. A driver using the web UI would have to edit the wizard's profiles.

### SNMP

- **Not on this model.** The datasheet lists "SNMP: No" [DS]. The user guide, which covers this model, has no SNMP screen and no mention of SNMP [UG].
- The shared CLI guide has an SNMP chapter (MIB-II, Zyxel private MIBs, `snmp-server` commands) and says to "check the feature comparison table … to see which models support the SNMP feature" [CLI §20.5]. That table has no SNMP row [UG §1.2]. No MIB files are offered for this model in Zyxel's download library [DL].
- So SNMP is off at factory settings because there is none. Whether `snmp-server` is accepted on this model at all is for the capture task. **[U]**

### NETCONF and other channels

- **NETCONF:** the CLI's Nebula commands are named `netconf` [CLI §9.2]. A process list in the CLI guide shows `netopeer-server` [CLI §4.16.3]. Nothing documents NETCONF as a local API for owners. **[U]** Its use looks like Nebula's own **[I]**.
- **ZON utility over ZDP:** a Windows tool that finds Zyxel devices by broadcast and can reboot, reset, change the admin password, upgrade firmware, switch NCC discovery and save the configuration [UG §2.3]. The protocol isn't published. **[U]**
- **CAPWAP (AP controller):** the NWA50AX PRO has "APC (AP Controller) Discovery: No" [UG Table 2].
- **No REST or JSON API is documented.**

## Factory state and first sign-in

- **Address.** DHCP client. Without a DHCP answer it falls back to `192.168.1.2` [UG §2.1, Table 5]. The factory management VLAN and its tagging aren't stated **[U]**. SSID profiles default to VLAN 1 [CLI Table 47].
- **Credentials.** User `admin`. The password is on the unit's label, or `1234` if the label has none [UG §4.2] [CLI cover].
- **Before sign-in.** A temporary Wi-Fi network named `Zyxel-xxxx` (the last four hex digits of the MAC address) with enhanced-open (OWE) security and NAT forwarding. The unit runs its own DHCP for it and sends the browser to `https://1.1.1.1` or `https://setup.zyxel.com` [UG §4.2, §13.1]. It is removed when setup is completed, or after 2 hours [UG Table 35]. So a factory unit is already broadcasting when it is plugged in.
- **First sign-in in the web UI** [UG §4.2]:
  1. sign in as `admin` with the label password and pick a language;
  2. choose **Standalone** or **Cloud Managed**, read the reminders, and Apply;
  3. for Standalone, **set a new password**, 4 to 63 printable characters with no spaces;
  4. sign in again with it;
  5. the setup wizard opens: time and country, uplink (DHCP or static), SSID, radio, summary [UG §7.2]. Exit leaves it without saving [UG §7.2.1].
- **Whether SSH at factory settings forces the same choice and password change isn't documented. [U]** An earlier private project observed that standalone mode only sticks if the password is changed in the same session ([earlier research](https://github.com/aquamoth/wrenway/blob/research/adoption-hardware/docs/research/adoption-hardware.md), marked as an observation there).
- **LLDP and DHCP vendor class:** neither document mentions LLDP or a DHCP vendor class (option 60). **[U]** The CLI guide mentions DHCP option 138 only for CAPWAP [CLI §11.1], which this model doesn't use.
- **Reset.** Hold the reset button until the power LED blinks, about ten seconds [UG §26.6]. Saved files and scripts survive a reset [UG §26.6].

## Network

- **Management VLAN.** One management interface. `manager ap vlan vlan-id <id> tag|untag` [CLI Table 32]. In the web UI, Configuration > Network > VLAN, with **As Native VLAN** meaning untagged [UG Table 60]. "The Zyxel Device only handles packets from the Ethernet port tagged with the same VLAN ID" [CLI §7.2]. A wrong setting makes the unit unreachable until reset [UG §10.3] [CLI §7.2]. The CLI guide's own text on `untag` contradicts itself (it says "untag" to send tagged packets) [CLI §7.2], so the exact behaviour must be read back on the unit. **[U]**
- **Uplink as a trunk.** There is one Ethernet port [DS]. Each SSID profile has a `vlan-id`, default 1. "If the VLAN ID is equal to the AP's native VLAN ID then traffic originating from the SSID is not tagged" [CLI Table 47]. So the port carries the management VLAN plus each SSID's VLAN, tagged unless it equals the native one **[I]**. There is no per-port VLAN table to set.
- **An SSID per VLAN.** Up to 8 SSID profiles per radio slot (`ssid profile <1..8>`) [CLI §12.3.2], from 64 profiles in all [UG Table 2]. Each profile picks its band, VLAN and security profile [CLI Table 47]. One SSID profile can serve both radios [CLI §12.3.2].
- **Forwarding mode.** SSIDs are either Local bridge or NAT (the unit's own DHCP and NAT) [UG Table 75]. NAT is the factory default [UG §13.1]. Adoption needs Local bridge.

## Wi-Fi parity with the OpenWrt access point

| Feature | OpenWrt access point (`openwrt/wifi.rs`) | NWA50AX PRO standalone |
|---|---|---|
| WPA2 personal with one shared password | `psk2` | Yes: `mode wpa2`, `wpa-psk` [CLI Table 49]. WPA3 personal and transition mode too [UG Table 2] |
| RADIUS MAC authentication on that PSK network | `auth_server`, `dynamic_vlan 2` | **No, as documented.** "Security Profile Radius Settings: No" [UG Table 2]. PSK and RADIUS exclusive per profile [CLI §4.7, §4.8]. The CLI guide lists `mac-auth activate` on security profiles [CLI Table 49], but not for which models **[U]** |
| VLAN from RADIUS (Tunnel-Private-Group-ID, [RFC 2868], [RFC 3580] §3.31) | `wifi-vlan` per group | **No.** No command or screen. The release notes mention "802.1x MAC authentication with VLAN assignment" only for Nebula mode [RN712P0] [RN710P4] |
| RADIUS Disconnect and CoA ([RFC 5176]) | DAS client set | **No.** Not documented |
| 802.11r on PSK | `ieee80211r`, `ft_psk_generate_local` | **Probably [U].** "802.11r Fast Roaming Support: Yes" [UG Table 2]. `dot11r activate` and `dot11r ft-over-ds activate` [CLI Table 49]. No mobility domain setting is documented. The user guide shows no 802.11r field for standalone |
| 802.11k/v | not set | Yes: `dot11k-v activate` [CLI Table 47] |
| Associated stations | ubus `iwinfo` | `show wireless-hal station info`: MAC, IPv4, slot, SSID, security, rates, RSSI, 802.11 features [CLI §4.12]. Web: Monitor > Wireless > Station Info [UG §9.5]. No VLAN field |
| Radio status | ubus | `show wlan slot<n>`, `show wlan slot<n> detail`, `show wireless-hal current channel` [CLI Table 42]. Web: Monitor > Radio List [UG §9.4] |
| Kick a station | Disconnect message | No command documented. Only a signal-strength threshold (`rssi-kickout`) [CLI §4.12] |
| Allow-list by MAC | — | Local MAC filter profile per SSID [CLI §12.6] [UG Table 75], no VLAN effect |

So the group-VLAN feature falls back to the group subnet on this model, as the map foresees.

## Standalone versus Nebula

- **Default.** "The Zyxel Device runs in standalone mode by default" [UG §1.1]. The mode is chosen at first web sign-in [UG §4.2].
- **Telling them apart.**
  - Web UI: the standalone dashboard shows **Management Mode** [UG Table 32]. In cloud mode the local UI offers only the dashboard and a few maintenance screens [UG §23.2].
  - CLI: `show netconf status` (NCC discovery on or off), `show nebula cloud status` and `show nebula claim status` (connected, registered) [CLI §9.2].
  - Credentials: a unit under Nebula uses the site's local credentials from the Nebula portal, not the label password [UG §26.3].
- **Becoming Nebula-managed.** With NCC discovery on, a unit that reaches the internet and is registered in Nebula switches itself to cloud mode, and Nebula's settings overwrite local ones [UG §2.2] [CLI §9.2]. `netconf inactivate` turns discovery off so it stays standalone [CLI Table 35]. Nebula needs outbound TCP 443, 4335 and 6667 and UDP 123 [UG §2.1.2].
- **Leaving Nebula.** Unregister the unit in Nebula, then press reset; the unit comes back with factory settings and the mode can be chosen again [UG §2.2]. Alternatively upload `conf/system-default.conf` over FTP and reboot [UG §2.2]. A V7.10 fix mentions an AP "removed from a Nebula organization and switched to standalone mode" [RN710P4]. Whether removal alone switches it, without a reset, isn't documented. **[U]**

## Siblings

- **Same firmware line, V7.12 Patch 1** (October 2026) [RN712P1]: NWA110AX, NWA210AX, WAX510D, WAX610D, WAX630S, WAX650S, NWA50AX, NWA55AXE, NWA90AX, NWA50AX PRO (ACGE), NWA55AX PRO, NWA90AX PRO, NWA55AX PTP, NWA220AX-6E, WAX620D-6E, WAX640S-6E, WAX655E, WAX300H. V7.12 Patch 0 and V7.10 Patch 4 list the same models [RN712P0] [RN710P4].
- **Same user guide** [UG §1.1]: NWA50AX, NWA90AX, NWA55AXE, NWA50AX PRO, NWA55AX PRO, NWA90AX PRO, plus the Wi-Fi 7 NWA30BE to NWA90BE MAX, which run V7.40, not V7.12 [UG Tables 1–4].
- **Which share the NWA50AX PRO's gaps** [UG Tables 1–2]:
  - no RADIUS settings, like this model: NWA50AX, NWA55AX PRO;
  - RADIUS and Enterprise settings: NWA90AX, NWA55AXE, NWA90AX PRO. Even these have no documented standalone MAC authentication or VLAN assignment.
  - The WAX and NWA110/210/220 models have their own user guides, which weren't read here.
- **Same CLI guide**: "NWA/IAP/WAX/WBE Series" [CLI].

## For the capture task

1. Is SSH on at factory settings? Does an SSH sign-in with the label password work before the web wizard, and does it force a mode choice or password change?
2. After choosing Standalone and setting the password, does the unit stay standalone if the web session ends before the wizard?
3. Which commands does V7.12(ACGE.1) accept: `snmp-server`, `mac-auth activate`, `dot11r activate`, `dot11r ft-over-ds`, `server-auth` on a `wpa2` profile with a PSK? Use `?` and Tab at each level.
4. Does `dot11r activate` work with `mode wpa2` and a PSK? Is the mobility domain in the beacons the same on two units, and does a client roam between them with FT?
5. The factory `show running-config`, `show manager vlan`, `show netconf status`, `show ip ssh server status`, `show ip ftp server status`, `show ip http server status`, `show socket listen`.
6. With the management VLAN tagged, what goes out of the port untagged, and are SSID VLANs tagged as expected? Read back `show manager vlan` after `tag` and after `untag`.
7. Does a change made over SSH without `write` really disappear after a power cut? Does `schedule-reboot`, unsaved, revert the unit on time?
8. How does the web UI send its changes: plain forms, a CGI with JSON, or CLI commands? Capture the sign-in, the first-sign-in mode and password pages, and one Apply.
9. Does the unit send LLDP? What does its DHCP request carry (option 60, option 12)? Does it answer at `192.168.1.2` too while it has a DHCP lease?
10. Does a station's VLAN appear anywhere in `show wireless-hal station info` output?
11. Does a factory reset clear the Nebula mode on a unit that was once in Nebula, and what does `show nebula claim status` say on a unit never registered?

## Sources

- [UG] Zyxel, *NWA30/50/55/90 Series User's Guide*, Version 7.12–7.40 Edition 1, 7/2026 (download library date August 3, 2026). <https://download.zyxel.com/NWA50AX_PRO/user_guide/NWA50AX%20PRO-UG.pdf>
- [CLI] Zyxel, *CLI Reference Guide NWA/IAP/WAX/WBE Series*, Version 7.12–7.40 Ed. 1, 8/2026 (download library date August 11, 2026). <https://download.zyxel.com/NWA50AX_PRO/cli_reference_guide/NWA50AX%20PRO_V7.12.pdf>
- [DS] Zyxel, *NWA50AX Pro Datasheet*, version 4 (footer 07/06/23). <https://download.zyxel.com/NWA50AX_PRO/datasheet/NWA50AX%20PRO_4.pdf>
- [RN712P1] Zyxel, *Access Points V7.12(P1)C0 Release Note*, October 19, 2026 (firmware 7.12(ACGE.1)C0, the current one). <https://download.zyxel.com/NWA50AX_PRO/firmware/NWA50AX%20PRO_7.12(ACGE.1)C0_2.pdf>
- [RN712P0] Zyxel, *Access Points V7.12(P0)C0 Release Note*, July 27, 2026. <https://download.zyxel.com/NWA50AX_PRO/firmware/NWA50AX%20PRO_7.12(ACGE.0)C0_2.pdf>
- [RN710P4] Zyxel, *Access Points V7.10(P4)C0 Release Note*, January 19, 2026. <https://download.zyxel.com/NWA50AX_PRO/firmware/NWA50AX%20PRO_7.10(ACGE.4)C0_2.pdf>
- [DL] Zyxel download library, NWA50AX PRO (lists the documents above; no MIB files), read December 2026. <https://www.zyxel.com/global/en/support/download?model=nwa50ax-pro>
- [RFC 2868] RADIUS Attributes for Tunnel Protocol Support (Tunnel-Private-Group-ID). <https://www.rfc-editor.org/rfc/rfc2868>
- [RFC 3580] IEEE 802.1X RADIUS Usage Guidelines, §3.31 (VLAN assignment). <https://www.rfc-editor.org/rfc/rfc3580>
- [RFC 5176] Dynamic Authorization Extensions to RADIUS (Disconnect and CoA). <https://www.rfc-editor.org/rfc/rfc5176>

[RFC 2868]: https://www.rfc-editor.org/rfc/rfc2868
[RFC 3580]: https://www.rfc-editor.org/rfc/rfc3580
[RFC 5176]: https://www.rfc-editor.org/rfc/rfc5176
