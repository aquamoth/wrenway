# What the first release's switches and access points let software do

Research for [issue #115](https://github.com/aquamoth/wrenway/issues/115). The question: what does each switch and access point of the first release let software do, so that adoption can be designed? Per model: the ways in, what can be set, how to do it safely, the trouble spots, and how a lab can stand in for it.

It builds on two earlier notes, which are not repeated here:

- [the status of switches and access points](https://github.com/aquamoth/wrenway/blob/research/switch-and-ap-status/docs/research/switch-and-ap-status.md) (issue #20), cited as [#20];
- [switch ports that follow the device](https://github.com/aquamoth/wrenway/blob/research/switch-ports-follow-the-device/docs/research/switch-ports-follow-the-device.md) (issue #23), cited as [#23].

The adoption rules come from [Grilling: what the appliance offers on each level of network hardware](https://github.com/aquamoth/wrenway/issues/21): RADIUS first (MAC authentication bypass on switches, MAC-based VLANs on access points), the vendor's API second, never break in, and adoption that can't lock anyone out.

Tags:

- **[V]** verified in the primary source named;
- **[S]** secondary: forum posts, community wikis, third-party copies of vendor documents;
- **[U]** unverified or inferred;
- **[O]** observed on one unit in an earlier private project. These are not published anywhere, so they need checking on another unit before anything relies on them.

Sources are listed at the end and cited inline as [S1], [S2] and so on.

## Summary

- **The first release's hardware** is one Zyxel GS1900-10HP (8 PoE+ ports and 2 SFP), two Netgear GS108T v1 (8 ports, from 2007), three Zyxel NWA50AX Pro access points, and a few unmanaged switches.
- **None of the three managed models can do the RADIUS route on a wired port.** The GS1900 and the GS108T v1 both have port-based 802.1X, with no MAC authentication bypass and no RADIUS-assigned VLAN [S1][S20]. On these switches, adoption means the appliance sets each port's VLAN itself, the "vendor's API second" route.
- **Neither switch has a documented configuration API.**
  - The GS1900's SSH and Telnet CLI is "for internal debug usage" and has no configuration mode on current firmware [S6][S7]. Its MIB list has MIB-II, RMON and the bridge MIB, and its private MIB adds only save, reboot and factory reset over SNMP [S2][S4]. Whether it accepts SNMP writes to the standard VLAN tables (Q-BRIDGE-MIB) is unknown until probed. Otherwise the way in is the web UI's CGI, which is undocumented.
  - The GS108T v1 has only the web UI, plus SNMP v1/v2c with MIB-II, the Ethernet MIB and the bridge MIB [S20][S21]. Its last firmware is from around 2010 **[U]**.
- **The NWA50AX Pro is two different products.**
  - **On Zyxel's firmware** it has no SNMP and no RADIUS settings ("Security Profile Radius Settings: No") [S30][S31]. A documented CLI over SSH can set SSIDs and a VLAN per SSID [S32]. It can't do "one Wi-Fi code, each device in its own VLAN".
  - **On OpenWrt**, which supports it since 23.05 [S40], it has everything adoption needs. It has a local JSON-RPC API (ubus over HTTP) and configuration with apply, confirm and automatic rollback after 60 s (rpcd's `uci apply`) [S42][S43]. hostapd gives RADIUS MAC authentication with a dynamic VLAN per device, and a Disconnect message to kick a device [S44].
- **Safety differs a lot.**
  - The GS1900 keeps a running and a startup configuration, so a change that isn't saved is undone by a power cycle. It also has two firmware images and a backup configuration [S1].
  - The GS108T v1 documents no save step, and its changes survived a power pull **[O]**. A bad push can be undone only by pushing again or by a factory reset.
  - OpenWrt's `uci apply` with rollback is the only built-in confirm-or-revert among the three.
- **Lab stand-ins.**
  - An OpenWrt VM with `mac80211_hwsim` runs the same ubus, UCI and hostapd as the real access point, including RADIUS VLANs [S45][S46].
  - Nothing emulates the two switches' firmware. Their stand-in is a recorded mock of the web CGI and SNMP, which drives a VLAN-filtering Linux bridge so traffic separates as it would on the real switch.
- **Recommendation: adopt the NWA50AX Pro on OpenWrt first, as an "OpenWrt access point" plugin.**
  - It is the only first-release model where RADIUS first works.
  - The first release's Wi-Fi promise, one network name and one code with the appliance's RADIUS picking each device's VLAN [#21], needs it.
  - It has a real API with rollback, and a VM can stand in for it.
  - The same plugin covers other OpenWrt access points (Cudy AP3000, Ubiquiti U6+, the NWA90AX Pro alias).
- **The GS1900-10HP comes second**, by pushing port VLANs. Probe SNMPv3 writes to Q-BRIDGE-MIB first, and fall back to the web CGI. Apply to the running configuration, check, then save.
- **The GS108T v1 stays reported**, not adopted. It is old, has no firmware updates, has no save/revert split, and allows one admin session.

## The hardware

| Role | Model | Managed | What it brings |
|---|---|---|---|
| Main switch | Zyxel GS1900-10HP, hardware revision B1 | smart, web-managed | 8 × 1 GbE PoE+ (77 W budget), 2 × SFP [S2] |
| Further switches | Netgear ProSafe GS108T v1 (×2) | smart, web-managed | 8 × 1 GbE, no PoE [S20][S21] |
| Access points | Zyxel NWA50AX Pro (×3) | standalone, Nebula cloud, or OpenWrt | Wi-Fi 6, MT7981, 1 × 2.5 GbE, 802.3at PD [S30][S33] |
| Unmanaged | D-Link DGS-1008D, Netgear GS105 v3, Sitecom LN-120, Zyxel ES-105A (10/100) | no | nothing to read or set |
| SFP module | Ubiquiti UACC-CM-RJ45-1G (copper 1 GbE) | — | passive, in the GS1900's SFP ports |

Candidates the earlier private project weighed but did not choose are in section 5.

## 1. Zyxel GS1900-10HP

Stock firmware V2.90(AAZI.3)C0, released October 2026. It fixes a pre-authentication out-of-bounds write [S3][S5]. The same firmware line covers the whole GS1900 series [S3].

### Ways in

- **Web UI (HTTP/HTTPS).** This is the only interface Zyxel supports for configuration: "It is recommended you use the Web Configurator to configure the Switch" [S1]. Pages are CGI calls of the form `dispatcher.cgi?cmd=<n>` [S8]. They are undocumented, so a plugin depends on the page layout of each firmware.
  - **[O]** Seen on V2.80 and V2.90:
    - The login form sends the password obfuscated: padded to 321 characters, with the length at fixed positions.
    - Sessions must be logged out (`cmd=4`). After about six sessions the switch refuses logins for some minutes, even with logouts.
    - Save is `cmd=6`, port status `cmd=799`, and the MAC table `cmd=2049`.
- **SNMP v1, v2c and v3.**
  - Communities can be read-only or read-write. SNMPv3 users can use MD5 or SHA authentication with privacy [S1].
  - **MIB list:** RFC 1213 MIB-II, RFC 2819 RMON (groups 1, 2, 3, 9), RFC 1215 traps, RFC 1493/4188 bridge MIB, and "Zyxel private common MIB" [S2]. Q-BRIDGE-MIB is not on the list, yet Zyxel staff point users to it for the forwarding table (`.1.3.6.1.2.1.17.7.1.2.2`), and Zyxel's own SNMP note reads VLAN status through it [S7b][S4b]. Reading it works **[S]**.
  - **The private MIB** (ZYXEL-ES-COMMON under `.1.3.6.1.4.1.890.1.15.3`) is read-only system information plus four writable objects [S4]:
    - `sysMgmtReboot` (`.2.1`);
    - `sysMgmtConfigSave` (`.2.2`, "saved the current configuration in memory into flash immediately");
    - `sysMgmtRestoreDefaultConfig` (`.2.3`);
    - `sysMgmtBootupImageIndex`.
  - **Writes.**
    - No source confirms or denies that the GS1900 accepts SNMP writes to Q-BRIDGE-MIB's `dot1qPvid`, `dot1qVlanStaticEgressPorts` or `dot1qVlanStaticUntaggedPorts` **[U]**.
    - Writing `ifAdminStatus` disables a port. PoE can't be switched over SNMP: Zyxel staff said so in 2019, for the GS1900-8HP, "given the fact it's our entry level switch" [S7c].
    - The datasheet lists "Firmware upgrade via SNMP" [S2].
  - **[O]** The factory configuration on V2.80 had SNMP on, with a read-write community named `public`. Zyxel staff also name `public` as the default [S7b]. Adoption must change or remove it first.
- **CLI over SSH or Telnet.**
  - Both are off in the factory configuration **[O]** and can be turned on in the web UI [S1].
  - Zyxel staff, 2018 and 2021: Telnet and SSH are "for internal debug usage only". The CLI offers only basic troubleshooting commands such as `show running-config` and `ping`, and "it can't enter configure mode" [S6][S7].
  - Older firmware (V2.20, 2016) still had a `configure` mode [S8]. That is no longer a way in.
- **Configuration files.**
  - **Backup:** the running, startup or backup configuration can be downloaded over HTTP or TFTP [S1].
  - **Restore:** a file can be uploaded "as the running configuration" [S1].
  - **[O]** The file is Cisco-like text, and the switch refuses one without its `! System Description …` header line. A restore replaces the whole configuration and reboots the switch, about 45 seconds. Anything the file doesn't mention goes back to the default, and the account and address lines are included. A file without them left a unit unreachable until a front-panel reset.
  - Zyxel's known issue: "If user tries to restore an illegal configuration (unofficial), login will always show authentication fail" [S3].
- **ZON utility (Zyxel Discovery Protocol).** It is a Windows tool that discovers Zyxel devices by broadcast. It can set the IP address, reset, reboot, upgrade firmware, change the password and save the configuration [S1][S2]. The protocol is not published **[U]**.
- **No cloud.** The GS1900 is not a Nebula model. Its management is local only [S2].

### What can be set

| Setting | On the GS1900-10HP | Through |
|---|---|---|
| VLANs | 802.1Q, up to 1K static VLANs [S3]. VLANs are created by list, and membership per VLAN and port is Excluded, Forbidden, Tagged or Untagged [S1 §20.2] | web; SNMP **[U]**; configuration file |
| Access and trunk, PVID | per port: PVID 1–4094, accepted frames (All, Tag Only, Untag Only), ingress filtering, "VLAN Trunk" to pass unknown VLANs [S1 §20.2.4] | web; SNMP `dot1qPvid` **[U]** |
| Management VLAN | yes [S2] | web |
| Port isolation | "Protected Port" per port [S1 §30.3] | web |
| Port status and counters | link, speed and duplex per port. Counters from interface, Ethernet-like and RMON MIBs [S1 §8] | SNMP MIB-II (32-bit, no `ifHighSpeed` unless IF-MIB answers **[U]**), RMON; web |
| MAC table | yes [S1 §10.2] | SNMP Q-BRIDGE `dot1qTpFdbTable` [S7b]; web |
| LLDP | LLDP and LLDP-MED, LLDP-power via MDI, remote neighbour table [S1 §15, §28][S2] | web. LLDP-MIB is not on the MIB list **[U]** |
| RADIUS and 802.1X | port-based 802.1X with RADIUS. One guest VLAN [S3]. **No MAC authentication bypass, no RADIUS-assigned VLAN, no host modes** [S1 §30.4][#23] | — |
| PoE | per port: on or off, priority (Critical/High/Medium/Low), power limit, schedule, mode (classification or consumption). The 77 W budget [S1 §19.4][S2] | web only. Not SNMP [S7c] |
| EEE | per port [S1 §19.3] | web |
| Firmware | two images (active and backup). Upload to either over HTTP or TFTP, then choose which one boots [S1 §33.1–33.2] | web, SNMP [S2], ZON |
| Save | the running configuration is written to startup by Save [S1 §34.3], by `sysMgmtConfigSave` [S4], or by ZON | web, SNMP, ZON |

### Doing it safely

- **Running and startup configurations.** Apply changes the running configuration only: "Make sure you save your configuration … each time you make changes" [S1 §34.3]. A change that isn't saved is undone by a reboot or a power cycle. This is the "power-cycling the switch undoes a failed adoption" that [#21] asks for. The appliance saves only after every device is reachable again, either with `sysMgmtConfigSave` or with the web UI's Save.
- **A backup configuration.** The switch stores a third configuration. Any of running, startup and backup can be copied over startup or backup [S1 §33.5]. The appliance can keep the pre-adoption configuration there.
- **Factory reset.** Hold the RESTORE button (B1 and later) for more than 6 seconds. The switch comes back as 192.168.1.1 or a DHCP address, `admin`/`1234`, within 2 minutes [S1 §3.4]. Also possible from the web UI, ZON or SNMP [S1 §33.6][S4]. **[O]** On first login after a reset the switch forces a password change.
- **Offline setup.** Everything is local. A switch with no DHCP server answers on 192.168.1.1 [S1].
- **A bad firmware push.** The backup image boots "when the active partition has problems during boot" [S1 §33.2]. Upload new firmware to the backup slot and switch over. The old image stays as a fallback **[O]**.
- **Order of changes.** Don't use a configuration-file restore for adoption. It replaces everything, reboots and can't go port by port, which [#21] requires. Use per-setting changes, web or SNMP, then Save.

### Trouble spots

- **No MAB.** Each port carries the VLAN the appliance sets. A port with an unmanaged switch behind it serves one access group [#23].
- **Undocumented web CGI.** Page numbers and form fields can change between firmware versions. A plugin should check the firmware version string (`sysSwVersionString` [S4]) against the versions it was tested on.
- **Login limits [O].** There are few sessions, and the switch locks out for minutes when they run out. A plugin must log out every time and keep one session for a whole push.
- **Security history.** Pre-authentication flaws were fixed in V2.90 patch 2 (a buffer overflow, CVE-2026-7273) and patch 3 (an out-of-bounds write) [S3][S3b]. Firmware before 2.50 had hardcoded credentials and a hardcoded encryption key (CVE-2019-15801, CVE-2019-15802) [S9]. Adoption should insist on the current firmware and keep management off client VLANs.
- **Firmware floor.** Zyxel requires V2.70 or later on serial numbers from S21… on, or powered devices fail to power up [S3].
- **Downgrade below V2.50** locks the admin account out until a factory reset [S3].
- **PoE and the access points.** The NWA50AX Pro needs 802.3at, about 20.5 W [S33]. Three fit in 77 W. Its 2.5 GbE PHY has a known 1 GbE link-flap bug, made worse by EEE. EEE is set per port on the GS1900, so adoption can turn it off on access-point ports [S1 §19.3][S47].

### OpenWrt on the GS1900-10HP

- OpenWrt's `realtek` target supports the A1 revision since before 25.12. 25.12 ships the userspace `realtek-poe` daemon for it [S10].
- **The B1 revision**, with a Realtek RTL8238 PSE behind a Nuvoton MCU, was added to `main` in July 2026, together with an in-kernel PoE driver controlled through `ethtool`. It is "verified across a cold power-cycle" [S11]. B1 is in snapshots only, not in 25.12.6 [S10] **[V]**.
- On OpenWrt the switch would have the same ubus, UCI and rpcd rollback as an OpenWrt access point (section 3), with DSA ports and bridge VLAN filtering. That is a far better API than the stock web CGI.
- It would not gain MAB. hostapd's `wired` driver is an 802.1X authenticator only **[U]**.
- **Cost:**
  - B1 needs a snapshot or the next release.
  - Recovery is over the serial header.
  - The stock firmware's dual image and backup configuration are lost.
  - Replacing the vendor firmware is the owner's decision, never the appliance's.

### Lab stand-in

No emulator runs the GS1900's firmware, and the RTL838x SoC doesn't run in QEMU **[U]**.

- **Control plane.** Record the real switch's web pages and SNMP answers per firmware version, and replay them from a mock. This is how [`testing.md`](../design/testing.md) already plans adoption plugins: "the behaviour recorded from a real switch then becomes a shallow mock".
- **Data plane.** Let the mock apply what it is told to a VLAN-filtering Linux bridge in a network namespace: PVID, membership, tagging. Lab clients then see the separation the real switch would give.
- **Lockout cases.** The mock should also play the switch's reboot after a configuration restore, its session limit, and the loss of unsaved changes on a "power cycle".

## 2. Netgear ProSafe GS108T v1

An 8-port smart switch from 2007. The manual is 202-10337-01, v1.0, December 2007 [S20]. Later GS108T versions (v2 from 2010, v3) are different hardware with different firmware. The GS108T v3 has MAC authentication bypass, MAC-based VLANs and a Lite CLI [#23]. **None of that applies to v1.**

### Ways in

- **Web UI.** The only full interface. One admin password (default `password`), an idle timeout (default 5 minutes) and an IP access list [S20 Table A-5][S20 §3].
  - **[O]** Login is `login.cgi` with the password and a timestamp. Settings are HTML pages that carry their state in JavaScript arrays (`vlanConfiguration.html`, `portPvidSettings.html`, `managementIp.html`). Only one admin session is allowed at a time.
- **SNMP v1 and v2c.** Off by default. Up to four management stations, each with a community and Read Only or Read Write access. Traps for reboot, link change and authentication failure [S20 §3, Table A-9].
  - **MIB list:** RFC 1213 MIB-II, RFC 1643 Ethernet MIB, RFC 1493 bridge MIB, RMON groups 1, 2, 3, 9 [S21]. No Q-BRIDGE-MIB, no IF-MIB 64-bit counters, no POWER-ETHERNET-MIB.
  - **No SNMPv3**, so a community string crosses the wire in clear [S21].
- **Smart Wizard Discovery utility.** A Windows tool that finds the switch, sets its address and upgrades firmware [S20 §1].
- **No CLI.** The manual describes no Telnet or SSH [S20].

### What can be set

| Setting | On the GS108T v1 | Through |
|---|---|---|
| VLANs | 802.1Q with 256 static VLANs, or port-based VLANs (8 groups) [S20 Table A-3][S21] | web |
| Access and trunk, PVID | membership per VLAN and port (untagged or tagged). PVID per port [S20 §4] | web |
| Management VLAN | one. **The default is 0, meaning every VLAN.** A new one cuts the old path at once [S20 §3] | web |
| Port status and counters | link, speed, duplex, statistics [S20 §6] | SNMP MIB-II, Ethernet MIB, RMON (32-bit **[U]**); web |
| MAC table | yes [S20 §4] | SNMP bridge MIB `dot1dTpFdbTable` **[U]**; web |
| LLDP | 802.1AB, global and per port [S20 §3][S21] | web |
| RADIUS and 802.1X | port-based 802.1X with a RADIUS primary and backup, one guest VLAN, re-authentication every 3600 s by default. Port control is Auto, Authorized or Unauthorized, for "a single client". **No MAB, no RADIUS-assigned VLAN** [S20 §5] | — |
| PoE | none [S20 Table A-1] | — |
| Firmware | one image. Download over TFTP or HTTP, or with Smart Wizard [S20 §1, §6]. Latest for v1 is said to be 3.0.4.10 **[U]** [S22] | web |
| Configuration | upload and download a configuration file over TFTP or HTTP [S20 §6] | web |

### Doing it safely

- **No save step.** The manual describes Apply and no separate save. **[O]** VLANs, PVIDs and the management VLAN survived a power pull. A bad push can't be undone by power-cycling.
- **Factory reset.** Use the Factory Defaults button on the front, or Maintenance > Reset > Factory Default. The address falls back to 192.168.0.239 when no DHCP server answers, and the password to `password` [S20 §6]. The front-panel Reset button only reboots [S20 §6].
- **Recovery after a bad push.** Re-upload a saved configuration file, or factory-reset and start again. There is no confirm timer.

### Trouble spots

- **Management on every VLAN by default** [S20 §3]. **[O]** Even with the management VLAN pinned, the switch CPU's own replies (ARP) went out tagged into every VLAN on a trunk port. A device in another access group could reach the admin page until management was pinned.
- **Age.** The hardware is from 2007. The firmware has had no update since around 2010 **[U]**. It has no SNMPv3 and no HTTPS **[U]**, and a single admin password.
- **One admin session [O].** An owner logged into the web UI blocks the appliance, and the reverse.

### Lab stand-in

The same recorded mock as the GS1900: replay its HTML pages and CGI answers, and drive a VLAN-filtering Linux bridge. With so few pages (VLANs, PVIDs, management VLAN), the mock is small.

## 3. Zyxel NWA50AX Pro

A Wi-Fi 6 access point on a MediaTek MT7981 with one 2.5 GbE port. It is powered by 802.3at PoE (20.5 W) or a 12 V adapter. 802.3af is "Not supported" [S33].

### On Zyxel's firmware (standalone)

Firmware 7.12(ACGE.1)C0, October 2026, fixes two CVEs that also affect standalone mode [S34].

- **Ways in.**
  - Web UI.
  - **A documented CLI over SSH or the 4-pin serial console** (zysh: `configure terminal`, profiles, `write`), with a published CLI reference [S31][S32].
  - ZON utility over ZDP [S31].
  - **No SNMP** ("SNMP: NO"; confirmed by Zyxel staff, 2024) [S30][S30b].
  - **Nebula** (NCC) cloud management, which needs the internet [S31].
- **What can be set.**
  - Up to 8 SSIDs per radio **[O]**, from 64 SSID profiles [S31].
  - A VLAN per SSID (`vlan-id`) and the management VLAN (`manager ap vlan vlan-id … tag|untag`) [S32].
  - Security up to WPA3-Personal, Layer-2 isolation, 802.11r/k/v [S31].
  - **No RADIUS on this model:** "Security Profile Radius Settings: No", "Enterprise Authentication Settings: No" [S31 Table 2].
    - The series-wide CLI has `mac-auth` and `server-auth` commands. **[O]** They are present in the shell.
    - The guide says "You cannot set up both a pre-shared key and a RADIUS server on the same security profile" [S32].
    - No RADIUS-assigned VLAN, fallback VLAN or CoA is documented [#23 via S31][S32].
  - PoE: none (it is a powered device).
- **Safety.**
  - Two firmware slots. Each stock upgrade flips the active one [S40].
  - Factory reset with the reset button [S31]. **[O]** From the shell: copy `/conf/system-default.conf` over the startup configuration and reboot.
  - Admin credentials are on the label or `1234` [S32]. **[O]** Standalone mode sticks only if the forced password change happens in the same session.
- **Trouble spots.**
  - **[O]** On 7.10(4), turning the factory NAT SSID into a bridged one from the CLI gave an SSID whose clients got DHCP but whose unicast IPv4 never left the access point. A factory reset and an SSID made by the web wizard fixed it. **CLI edits are not equivalent to the web UI's**, so a plugin driving the stock CLI would need care.
  - **[O]** The setup wizard set the country to US and left the 5 GHz radio on the default profile.
- **Verdict.** On stock firmware the access point can carry one SSID per access group, each on its own VLAN. It can't give each device its own VLAN behind one network name and one code. That is what [#21] promises for the first release.

### On OpenWrt

- **Support.** One device definition, `zyxel_nwa50ax-pro` (also the NWA90AX Pro), since 23.05 [S40][S41]. It is in 25.12 [S41].
- **Install.** Upload the factory image from the stock web UI. **OpenWrt must land in slot A**: if the stock firmware has been upgraded an odd number of times, the install fails and needs serial recovery [S40][S48].
- **Ways in.**
  - **ubus as JSON-RPC 2.0 over HTTP(S)** at `/ubus` (uhttpd), after a `session login`. ACLs limit a session to the methods it needs [S42][#20].
  - **UCI through rpcd**: `get`, `set`, `add`, `delete`, `changes`, `commit`, and **`apply` with `rollback: true`**. It reverts by itself after `timeout` seconds (60 by default) unless `confirm` is called [S43].
  - SSH.
  - Optionally SNMP and lldpd as packages [#20].
- **What can be set.** Everything in UCI:
  - SSIDs, bridge VLANs on `eth0` (one software bridge, no DSA switch);
  - per-device VLANs through `wifi-vlan` sections;
  - RADIUS MAC authentication on a PSK SSID (`auth_server`/`auth_secret`, giving `macaddr_acl=2`);
  - a Disconnect/CoA port (`radius_das_client`, `radius_das_port 3799`);
  - 802.11r/k/v [S44][S49].
  - hostapd falls back to the SSID's base network when RADIUS names a VLAN the access point doesn't have, so a mistake fails closed if the base network is Untrusted [S44].
- **Status.** Per-station signal, rate and bytes (`hostapd.*` `get_clients`), radio survey, port counters, and iperf3 as an endpoint [#20].
- **Safety.**
  - `uci apply` with rollback is a confirm window on the access point itself [S43].
  - Rollback snapshots live in RAM (`/var`) **[U]**. A reboot inside the window keeps the new, committed configuration, so the appliance should confirm only once it can reach the access point and see a client authenticate.
  - Firmware updates with `sysupgrade`. Recovery is U-Boot TFTP over the serial header (115200 8N1). Never connect VCC: 12 V sits next to the header [S40].
  - Going back to stock firmware needs the serial console [S50].
- **Trouble spots** (from the earlier private project's verification, all with public sources):
  - the GPY211 PHY drops 1 GbE links on some newer units. EEE off is the fix [S47];
  - an open 802.11r race on MT7981 [S51];
  - hostapd sends no `Service-Type = Call-Check` in MAC-auth requests, so a RADIUS "unknown MAC → Untrusted" rule must not depend on it [S44];
  - the Disconnect port must be set directly, since 25.12's scripts don't wire it up for PSK SSIDs [S49].

### Lab stand-in

An OpenWrt image (x86-64 or armsr) in QEMU, with `kmod-mac80211-hwsim` [S45].

- mac80211 gives AP_VLAN to any driver without `SW_CRYPTO_CONTROL`, and hwsim doesn't set it [S46]. hostapd's own test suite runs dynamic VLANs with RADIUS on hwsim (`test_ap_vlan_wpa2_radius`) [S52].
- So the same ubus, UCI, rpcd rollback and hostapd RADIUS path run in the lab as on the access point.
- What the lab can't show: the MT7981 firmware and PHY bugs, PoE, and radio range.

[`testing.md`](../design/testing.md) already names "OpenWrt VMs as access points" for the adoption work, and `vwifi` for Wi-Fi clients.

## 4. Unmanaged switches and the SFP module

The D-Link DGS-1008D, Netgear GS105 v3, Sitecom LN-120 and Zyxel ES-105A have nothing to read or set. They show up only as an "unmanaged segment", inferred from several MACs behind one managed port [#20]. Every device behind one shares that port's access group [#23].

The Ubiquiti UACC-CM-RJ45-1G is a copper SFP module. The GS1900 sees it as an SFP port link. Whether the GS1900 reads diagnostics from it is **[U]**.

## 5. Candidates the earlier private project considered

These are listed so later plugins can be ranked. Facts are from [#20] and [#23] unless cited.

| Model | Outcome for adoption |
|---|---|
| Zyxel XMG1915-10E/-10EP | no 802.1X at all. Its CLI is support-only. Nebula mode is cloud. Like the GS1900, but worse for RADIUS [#23] |
| Netgear MS308E, MS108EUP ("Plus" class) | no SNMP, no 802.1X. Reported at best [#23] |
| D-Link DGS-1100-08V2 | SNMP v1/v2c. 802.1X and MAB not confirmed **[U]** |
| Zyxel XMG-108HP | unmanaged |
| Zyxel NWA90AX Pro | same OpenWrt image as the NWA50AX Pro [S41]. Stock has RADIUS settings, but still no documented VLAN assignment |
| Ubiquiti U6+ | same MT7981 radio, with the SoC's own PHY (no GPY211). OpenWrt. On stock firmware it needs a UniFi controller [#20] |
| Cudy AP3000 / AP3000 Outdoor | MT7981, supported by OpenWrt [S53] |
| Ubiquiti U7 Lite | UniFi only. Its local API has read-only ports [#23] |

**Every access point on the list that runs OpenWrt is covered by one OpenWrt plugin.** Every switch on the list lacks the RADIUS route, except the GS108T **v3** generation, which the first release doesn't have.

## 6. Recommendation: what to adopt first, and how

### First: the NWA50AX Pro, as an "OpenWrt access point" plugin

Why first:

1. **It is the only first-release model where RADIUS first works.** The switches lack MAB.
2. **The first release's Wi-Fi depends on it.** One network name, one code, and a VLAN per device picked by the appliance's RADIUS [#21] need hostapd's dynamic VLAN. Stock firmware can't do it [S31].
3. **It has a real, documented API with a rollback**, so adoption can follow the confirm-window model the core already has.
4. **The lab can run the same software.**
5. **One plugin serves many models.** It adopts "an OpenWrt access point" by board name, starting with the NWA50AX Pro.

How:

1. **Before adoption (the owner, guided).**
   - Flash OpenWrt from the stock web UI, after checking the slot rule ("Current Image num").
   - This is a published guide, not something the appliance does. Replacing firmware is the owner's act, and the stock firmware gives no safe way back [S50].
   - The guide lives with the plugin, which offers only what this device can do.
2. **Adoption (the plugin).**
   - Find the access point by a scan or its lease.
   - Log in over HTTPS with the first-boot password the owner sets.
   - Install a session ACL of its own.
   - Push the configuration with `uci apply` and `rollback: true`:
     - the management VLAN;
     - a trunk on `eth0` with the access groups' VLANs;
     - one SSID with the network's code;
     - RADIUS MAC authentication pointing at the appliance;
     - `wifi-vlan` entries per group;
     - the Disconnect port;
     - EEE off.
   - `confirm` only after the appliance reaches the access point again and a test client authenticates.
3. **Afterwards.**
   - Moving a device to another group changes only the appliance's RADIUS answer, plus a Disconnect.
   - The plugin reads back the UCI state on a schedule to notice hand edits, a reset, or a changed password ("broken" adoption, per CONTEXT.md).

### Second: the GS1900-10HP, by pushing port VLANs

1. **Probe once per firmware version.**
   - Over SNMPv3 (auth and privacy), try writing `dot1qPvid` and `dot1qVlanStaticEgressPorts`/`UntaggedPorts` on a spare port. Read them back, then reboot without saving and check they're gone.
   - If that works, SNMP is the plugin's way in, with `sysMgmtConfigSave` to save [S4]. If not, use the web CGI, pinned to tested firmware versions.
2. **Adopt port by port.**
   - Set each port's VLAN to its device's group, with the owner's port last and the uplink untouched [#21].
   - The changes stay in the running configuration until every device is reachable, then Save.
   - A failed adoption is undone by a power cycle [S1 §34.3].
3. **On every adoption.** Remove the factory read-write `public` community **[O][S7b]**, pin management to its own VLAN, turn off EEE on access-point ports, and set PoE only on ports that power access points.
4. **Read back** VLANs, PVIDs and the MAC table on a schedule. A `coldStart` trap or a reset `sysUpTime` is the cue to check sooner [#23].
5. **Later:** OpenWrt on the GS1900-10HP B1 once it is in a release [S11]. That would move the switch onto the same plugin style as the access point.

### Not adopted: the GS108T v1

Keep it **reported**: reachable, link and counters over SNMP v1/v2c read-only, LLDP, and the MAC table. The owner sets its VLANs by hand, with Claude's help if they like.

Adopting it would mean scraping the web pages of firmware from around 2010. It has no save/revert split and one admin session, and its management leaks into every VLAN. The honest advice to an owner is a newer switch with MAB, for example the GS108T **v3** generation [#23].

### What this asks of the first plugin's hooks

This feeds "Left for the first plugin" in [`plugins.md`](../design/plugins.md):

- **Secrets:** each adopted unit's admin password, SNMPv3 keys, and the RADIUS shared secret. These are plugin data beyond settings.
- **State outside revisions:** the last configuration read back from each unit, to notice hand edits.
- **A RADIUS hook in the core:** the plugin needs the appliance's RADIUS server address, its secret, and the VLAN for each access group. It never needs the device list itself. The core answers RADIUS.
- **The confirm window:** an adoption is a risky change. Its rollback must reach the unit too. OpenWrt's `uci rollback` and the GS1900's "don't save, power cycle" are the two mechanisms a plugin can map onto it.

### To test on hardware before promising

1. Whether the GS1900 accepts SNMP writes to Q-BRIDGE-MIB, and over SNMPv3.
2. Whether the GS1900 exposes IF-MIB 64-bit counters, `ifHighSpeed` and LLDP-MIB, despite the datasheet's MIB list.
3. rpcd's rollback on the NWA50AX Pro across a reboot inside the window.
4. A Disconnect-Request on a PSK SSID moving a device to its new VLAN on the real access point [S49].
5. The GPY211 link on the GS1900's ports with EEE off.

## Sources

Zyxel GS1900-10HP

- [S1] Zyxel, GS1900 Series User's Guide, Version 2.90 Edition 2, 03/2025 (default login, §3.4 reset, §4.1 ZON, §8 port counters, §10.2 MAC table, §15 and §28 LLDP, §19.3 EEE, §19.4 PoE, §20.2 VLAN, §30.3 port isolation, §30.4 802.1X, §32.3 SNMP, §32.6 Telnet/SSH, §33 firmware and configuration files, §34.3 save). <https://download.zyxel.com/GS1900-10HP/user_guide/GS1900-10HP_V2.90_Ed2.pdf>
- [S2] Zyxel, GS1900 Series datasheet, 16/11/22 (PoE budget 77 W, MIB list, "Firmware upgrade via SNMP", dual images and configuration files, ZON, LLDP-MED, ordering and hardware revisions). <https://download.zyxel.com/GS1900-10HP/datasheet/GS1900-10HP_12.pdf>
- [S3] Zyxel, GS1900 Series V2.90(Axxx.3)C0 Release Note, October 20, 2026 (CVE fix, known issues, limits: 1K static VLANs, 1 guest VLAN, V2.70 floor for S21… serials). <https://download.zyxel.com/GS1900-10HP/firmware/GS1900-10HP_2.90(AAZI.3)C0_2.pdf>
- [S3b] Zyxel, GS1900 Series V2.90(Axxx.2)C0 Release Note (CVE-2026-7273). <https://download.zyxel.com/GS1900-10HP/firmware/GS1900-10HP_2.90(AAZI.2)C0_2.pdf>
- [S4] Zyxel, GS1900-10HP MIB file version 16 (ZYXEL-ES-COMMON, ZYXEL-ES-SMI, ZYXEL-SYSTEM-MGMT-MIB and `GS1900_COMMON-MIB_SUPPORT.xlsx` listing the R/W objects). <https://download.zyxel.com/GS1900-10HP/mib_file/GS1900-10HP_16.zip>. [S4b] Zyxel, GS1900 Series SNMP support note v2.00, Nov. 2022 (reading VLAN status through Q-Bridge), in the application note bundle. <https://download.zyxel.com/GS1900-10HP/application_note/GS1900-10HP_2.0.zip>
- [S5] Zyxel download library for the GS1900-10HP (firmware 2.90(AAZI.1–3), dates, checksums). <https://www.zyxel.com/global/en/support/download?model=gs1900-10hp>
- [S6] Zyxel Community, staff: GS1900 CLI is for internal debugging (2018). <https://community.zyxel.com/en/discussion/6861/gs1900-8-switch-cli-reference-guide>
- [S7] Zyxel Community, staff: no configure mode over SSH; basic troubleshooting commands only (June 2021). <https://community.zyxel.com/en/discussion/comment/32268>. [S7b] Zyxel Community, staff: default community `public`, forwarding table through Q-BRIDGE-MIB `.1.3.6.1.2.1.17.7.1.2.2` (2017). <https://community.zyxel.com/en/discussion/comment/844/>. [S7c] Zyxel Community, staff: GS1900-8HP doesn't support PoE on/off via SNMP (April 2019). <https://community.zyxel.com/en/discussion/comment/22310>
- [S8] Community write-up of a GS1900-16 A1 on V2.20: `dispatcher.cgi?cmd=538` for Telnet, the CLI's `configure` mode on that firmware. <https://github.com/plembo/onemoretech/wiki/xyxel-gs1900-16-setup>
- [S9] NVD, CVE-2019-15802 (GS1900 before 2.50, hardcoded encryption key); CVE-2019-15801 (encrypted passwords in the firmware for a diagnostics menu). <https://nvd.nist.gov/vuln/detail/CVE-2019-15802>, <https://nvd.nist.gov/vuln/detail/CVE-2019-15801>
- [S10] OpenWrt, `target/linux/realtek/image/rtl838x.mk` on `main` (A1 and B1 with `kmod-pse-realtek-mcu-uart`) and on `openwrt-25.12` (A1 only, `realtek-poe`). <https://github.com/openwrt/openwrt/blob/main/target/linux/realtek/image/rtl838x.mk>, <https://github.com/openwrt/openwrt/blob/openwrt-25.12/target/linux/realtek/image/rtl838x.mk>
- [S11] OpenWrt commits 13cb708691 "realtek: add support for Zyxel GS1900-10HP B1" (2026-07-18) and 101fcccac5 "move A1 PoE to in-kernel PSE driver", PR #24283. <https://github.com/openwrt/openwrt/commit/13cb708691>, <https://github.com/openwrt/openwrt/commit/101fcccac5>, <https://github.com/openwrt/openwrt/pull/24283>. The OpenWrt wiki's device page was behind a bot wall and not read.

Netgear GS108T v1

- [S20] NETGEAR, GS108T Smart Switch Software Administration Manual, 202-10337-01, v1.0, December 2007 (Smart Wizard, management VLAN, SNMP V1/V2, LLDP, VLANs and PVID, RADIUS and 802.1X, reset, file upload and download, Appendix A defaults). <https://www.downloads.netgear.com/files/GS108T_UM_11Feb08.pdf>
- [S21] NETGEAR, ProSafe 8-Port Gigabit Smart Switch GS108T data sheet, D-GS108T-2, 2008 (802.1X with guest VLAN, SNMP v1/v2c, MIB list, 256 static VLANs, LLDP). Read from a reseller-hosted copy. <https://cdn.blueally.com/netguardstore/datasheets/switch/gs108t_ds.pdf>
- [S22] Softpedia listing of GS108Tv1 firmware 3.0.4.10 (not a NETGEAR source; NETGEAR's own download server refused automated access). <https://drivers.softpedia.com/get/FIRMWARE/NETGEAR-GS108Tv1-Switch-Firmware-30410.shtml>

Zyxel NWA50AX Pro

- [S30] Zyxel, NWA50AX PRO specifications ("SNMP: NO", operating modes). <https://www.zyxel.com/global/en/products/wireless/nwa50ax-pro/specifications>. [S30b] Zyxel Community, staff reply, May 2024. <https://community.zyxel.com/en/discussion/22632/nwa50ax-pro-no-snmp-referral-into-configuration-section-nor-manual>
- [S31] Zyxel, NWA30/50/55/90 Series User's Guide (Table 2: Radius Settings No, 64 SSID profiles, 4-pin serial console, NCC discovery; §2.3 ZON; §16.6 SSH). <https://download.zyxel.com/NWA50AX_PRO/user_guide/NWA50AX%20PRO-UG.pdf>
- [S32] Zyxel, CLI Reference Guide NWA/IAP/WAX/WBE Series, Version 7.12–7.40 Ed. 1, 8/2026 (default login, `manager ap vlan vlan-id`, SSID `vlan-id`, PSK and RADIUS exclusive, `write`). <https://download.zyxel.com/NWA50AX_PRO/cli_reference_guide/NWA50AX%20PRO_V7.12.pdf>
- [S33] Zyxel, NWA50AX PRO datasheet v4 (802.3at 20.5 W, 802.3af not supported, 12 V adapter). <https://download.zyxel.com/NWA50AX_PRO/datasheet/NWA50AX%20PRO_4.pdf>
- [S34] Zyxel, Access Points V7.12(P1)C0 Release Note, October 19, 2026 (CVE-2026-6837, CVE-2026-8508 in standalone too). <https://download.zyxel.com/NWA50AX_PRO/firmware/NWA50AX%20PRO_7.12(ACGE.1)C0_2.pdf>

OpenWrt, hostapd and Linux

- [S40] OpenWrt commit f0445746f6 "mediatek: add support for ZyXEL NWA50AX Pro" (slot A rule, UART pinout with 12 V beside it, TFTP recovery). <https://github.com/openwrt/openwrt/commit/f0445746f6fd96fc7c5394b238153bd2ff22bc5b>
- [S41] OpenWrt `target/linux/mediatek/image/filogic.mk` (`zyxel_nwa50ax-pro`, alias NWA90AX Pro). <https://github.com/openwrt/openwrt/blob/openwrt-25.12/target/linux/mediatek/image/filogic.mk>
- [S42] OpenWrt uhttpd `ubus.c` (JSON-RPC at `/ubus`). <https://github.com/openwrt/uhttpd/blob/master/ubus.c>
- [S43] OpenWrt rpcd `uci.c` (methods `apply` with `rollback` and `timeout`, `confirm`, `rollback`) and `include/rpcd/uci.h` (`RPC_APPLY_TIMEOUT 60`), at d99f703e40. <https://github.com/openwrt/rpcd/blob/master/uci.c>, <https://github.com/openwrt/rpcd/blob/master/include/rpcd/uci.h>
- [S44] hostapd `src/ap/ieee802_11_auth.c` (MAC-ACL RADIUS query, no Service-Type, invalid VLAN falls back), at the commit OpenWrt 25.12 builds. <https://w1.fi/cgit/hostap/tree/src/ap/ieee802_11_auth.c?id=ca266cc24d8705eb1a2a0857ad326e48b1408b20>
- [S45] OpenWrt `package/kernel/mac80211/Makefile` (`kmod-mac80211-hwsim`). <https://github.com/openwrt/openwrt/blob/openwrt-25.12/package/kernel/mac80211/Makefile>
- [S46] Linux v6.12 `net/mac80211/main.c` (AP_VLAN added unless `SW_CRYPTO_CONTROL`) and `drivers/net/wireless/virtual/mac80211_hwsim.c` (doesn't set it). <https://github.com/torvalds/linux/blob/v6.12/net/mac80211/main.c>, <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/virtual/mac80211_hwsim.c>
- [S47] openwrt/openwrt#14192, GPY211 link flapping (open; EEE workaround). <https://github.com/openwrt/openwrt/issues/14192>
- [S48] openwrt/openwrt#14566, an NWA50AX Pro needing UART recovery after flashing the wrong slot. <https://github.com/openwrt/openwrt/issues/14566>
- [S49] OpenWrt 25.12 `wifi-scripts` `ap.uc` and the `wireless.wifi-iface` schema (`auth_server`, `radius_das_client`, `radius_das_port`, `wifi-vlan`, `radius_auth_req_attr`). <https://github.com/openwrt/openwrt/blob/openwrt-25.12/package/network/config/wifi-scripts/files-ucode/usr/share/ucode/wifi/ap.uc>, <https://github.com/openwrt/openwrt/blob/openwrt-25.12/package/network/config/wifi-scripts/files-ucode/usr/share/schema/wireless.wifi-iface.json>
- [S50] heimnetz.de forum, going back from OpenWrt to Zyxel firmware on the NWA50AX Pro (serial needed). **[S]** <https://forum.heimnetz.de/threads/zyxel-nwa50ax-pro-von-openwrt-zurueck-auf-original-firmware.6918/>
- [S51] openwrt/mt76#1098, 802.11r "key addition failed" on MT7981; fix PR openwrt/openwrt#23181 (open). <https://github.com/openwrt/mt76/issues/1098>, <https://github.com/openwrt/openwrt/pull/23181>
- [S52] hostapd tests, `tests/hwsim/test_ap_vlan.py` (`test_ap_vlan_wpa2_radius` and others on mac80211_hwsim). <https://w1.fi/cgit/hostap/tree/tests/hwsim/test_ap_vlan.py>
- [S53] OpenWrt `filogic.mk` on `main` (`cudy_ap3000-v1`, `cudy_ap3000outdoor-v1`). <https://github.com/openwrt/openwrt/blob/main/target/linux/mediatek/image/filogic.mk>
