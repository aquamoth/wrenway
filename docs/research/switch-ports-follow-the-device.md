# Switch ports that follow the device's access group

Research for [issue #23](https://github.com/aquamoth/wrenway/issues/23). The question: how can a switch port put whatever device is plugged into it into that device's own access group, and keep that true when the device moves to another port or another group? It has to work offline, without an AI agent for each change. The owner, or an agent over MCP, may configure a switch once by following instructions.

This builds on [the status of switches and access points](https://github.com/aquamoth/wrenway/blob/research/switch-and-ap-status/docs/research/switch-and-ap-status.md) (issue #20), which covered reading switches over SNMP, LLDP and forwarding tables. That note is cited here as [#20].

The assumption throughout is **one VLAN per access group**, with the appliance routing and filtering between VLANs. Sources are listed at the end and cited inline as [S1], [S2] and so on. Anything I could not confirm against a primary source is marked **[unverified]**. My own conclusions, where no source states them, are marked **[inference]**.

## Summary

- **Only one mechanism lets a VLAN follow a device on any switch, without the appliance touching the switch after setup:** MAC authentication bypass (MAB) with a RADIUS-assigned VLAN. The switch asks a RADIUS server about each new MAC on an access port, and the answer carries the VLAN (RFC 3580 tunnel attributes) [S1]. With FreeRADIUS on the appliance, the appliance's device list is the source of truth, and moving a device to another group is a change on the appliance alone. The switch is configured once.
- **Support is good on four of the six families, and missing exactly on the cheapest models.**
  - Supported: Netgear GS108T v3, TP-Link Omada switches, MikroTik CRS3xx on RouterOS, and UniFi Lite, Standard and Pro switches.
  - Missing: Zyxel GS1900 (802.1X but no MAB, and dynamic VLANs disputed), Zyxel XMG1915 (no 802.1X at all), Netgear MS308E and the "Plus" class, MikroTik SwOS, and UniFi Flex and Ultra.
- **Several devices on one port is where the families split.** Netgear (MAC-based mode), newer Omada firmware and UniFi ("Multiple Credentials") authenticate each MAC separately and may give each its own VLAN. Per-MAC VLANs on one port are documented on paper and unverified on hardware. MikroTik RouterOS and older Omada firmware assign one VLAN per port, so everything behind an unmanaged switch gets the first device's VLAN.
- **The fallback is a static MAC-to-VLAN table**, a per-device rule the switch applies on every port, for untagged traffic only. It exists on the Zyxel XMG1915, Netgear GS108T v3, TP-Link Omada (12 entries), and MikroTik CRS1xx/2xx and CRS3xx. Only MikroTik has a documented API to push it. Elsewhere it would be a web-UI change per device, which defeats the point.
- **Noticing a move needs nothing extra once RADIUS is in place.** Every Access-Request and accounting record names the switch, the port and the MAC [S1][S5]. For switches without RADIUS, forwarding-table polling from [#20] does the same job more slowly. No standard SNMP trap reports "configuration changed" [S11], so detecting hand edits means reading the switch's state back and comparing it.
- **Confirm-or-revert barely exists on these switches.** Only MikroTik has something close (Safe Mode). On Zyxel and Omada, changes that are applied but not saved are lost on reboot, which can serve as a crude rollback. Netgear saves on every Apply. With the RADIUS design the switch configuration doesn't change after setup, so this matters mostly for the one-time setup.

## 1. VLANs that follow the device

### 1.1 MAB with a RADIUS-assigned VLAN (the standard route)

How it works:

- **The attributes.** RFC 3580 §3.31 assigns a VLAN with `Tunnel-Type = VLAN (13)`, `Tunnel-Medium-Type = 802 (6)` and `Tunnel-Private-Group-ID = <VLAN ID>`, the ID being 1–4094 sent as a string [S1]. VLAN names in that attribute are vendor practice, not in the RFC [S1]. RFC 4675 adds `Egress-VLANID` and `Egress-VLAN-Name`, which only set egress membership, never the port's untagged ingress VLAN. A switch that can't apply an attribute it receives must treat the Access-Accept as a reject [S2].
- **MAB is not a standard.** No IETF or IEEE document defines it. The nearest standard hook is RADIUS Service-Type `Call-Check`, "typically based on the Called-Station-Id or Calling-Station-Id" [S3], which RFC 3580 says is "most commonly used" with 802.1X [S1 §3.5]. Each vendor decides what it sends as username and password, and in what MAC format.
- **The MAC format.** RFC 3580 §3.21 fixes `Calling-Station-Id` as upper case with dashes, e.g. `00-10-A4-23-19-C0` [S1]. FreeRADIUS 3.2's shipped `rewrite_calling_station_id` policy rewrites any of the usual forms into exactly that [S4]. The appliance should key its lookup on the normalised `Calling-Station-Id`, not on whatever the switch puts in `User-Name`.
- **802.1X and several devices on one port.** 802.1X-2020 defines optional "virtual ports" created on demand per peer MAC [S6]. That model is tied to MACsec connectivity associations. Giving each MAC on one port its own VLAN ("multi-auth" and similar modes) is vendor practice, not standard [S2 §1.3][S6]. I could not read the 802.1X-2020 clause text itself, which is paywalled **[unverified]**.

Per family:

| Family | 802.1X | MAB | RADIUS-assigned VLAN | Several MACs per port | Sources |
|---|---|---|---|---|---|
| Zyxel GS1900 | yes, one guest VLAN | **no** | disputed by Zyxel staff, absent from the guide. Treat as **no** | no host mode: after the first client authenticates, the port is open to all | [S20][S20b][S20c] |
| Zyxel XMG1915 | **no** | **no** | **no** | — | [S21][S21b][S21c] |
| Netgear GS108T v3 / GS110TP v3 | yes | yes, in MAC-based mode only. The 2021 manual limited it to the GS110TPP. The 2024 manual names no model limit | yes ("VLAN Assignment Mode"). An optional "Dynamic VLAN Creation Mode" creates the VLAN if missing | "MAC Based" mode authenticates each MAC. The datasheet says devices "can authenticate on the same port but under different VLAN assignment policies" | [S24][S24b][S24c] |
| Netgear MS308E and GS105E/GS108E "Plus" | no | no | no | — | [S25][S25b] |
| TP-Link Omada (TL-SG2008 / SG2210P class) | yes, port-based or MAC-based (MAC-based is the CLI default) | yes (`dot1x mab`) | yes (`dot1x vlan-assignment`). The switch creates a missing VLAN | older firmware: VLAN assignment works only in port-based mode, one VLAN per port. Controller 6.2+ "with compatible firmware" allows it in MAC-based mode | [S26][S26b][S26c][S26d] |
| MikroTik RouterOS (CRS3xx) | yes (`/interface/dot1x/server`) | yes (`auth-types=mac-auth`) | yes. Needs bridge `vlan-filtering=yes`, which CRS3xx offloads to hardware | all hosts are accepted once one authenticates. The VLAN is the port's one untagged VLAN | [S30][S30b] |
| MikroTik RouterOS (CRS1xx/2xx) | yes | yes | yes, but bridge VLAN filtering switches off hardware offload on these models, so traffic goes through the CPU **[inference]** | as CRS3xx | [S30][S30c] |
| MikroTik SwOS / SwOS Lite | **no** | **no** | **no** | — | [S33][S33b] |
| UniFi Lite / Standard / Pro | yes | yes ("MAC Address" mode) | yes ("RADIUS Assigned VLAN Support") | "Multiple Credentials" authenticates each client. Different VLANs per MAC on one port are **[unverified]** | [S34][S34b][S34c] |
| UniFi Flex, Flex Mini, Ultra | **no** | **no** | **no** | — | [S34d] |

What each sends in MAB:

- **Netgear GS108T v3:** not documented **[unverified]**.
- **TP-Link standalone:** username and password are the MAC as 12 lowercase hex digits with no separators, e.g. `aabbccddeeff` [S26b]. The Omada controller can choose among six formats (`macFormat`) [S26d].
- **MikroTik:** `mac-auth-mode` is `mac-as-username` (default) or `mac-as-username-and-password`. `radius-mac-format` offers six formats and defaults to `XX:XX:XX:XX:XX:XX` [S30].
- **UniFi:** the MAC as username and password, documented as `AABBCCDDEEFF`. The format selector exists only for Wi-Fi [S34].
- **Zyxel:** n/a.

The appliance must therefore accept every common format and normalise it, which FreeRADIUS's `rewrite_calling_station_id` already does [S4].

Fallback VLANs when authentication fails or the server is down:

- **Netgear:** a per-port guest VLAN and unauthenticated VLAN after three failures. Only one method in the 802.1X list, with no fallback when RADIUS is unreachable. What happens to existing sessions then is **[unverified]** [S24].
- **TP-Link:** a guest VLAN, with no critical or server-failed VLAN documented. Dead-server detection commands exist "only for certain devices" **[unverified on the SG2008]** [S26].
- **MikroTik:** `reject-vlan-id` (on Access-Reject), `guest-vlan-id` (no 802.1X and no MAB answer) and `server-fail-vlan-id` (RADIUS timeout). All three need bridge VLAN filtering [S30].
- **UniFi:** a "fallback VLAN" appears in release notes. Where it is configured and when it applies is **[unverified]** [S34c].

### 1.2 Static MAC-to-VLAN tables (no RADIUS)

The switch holds a table of `MAC → VLAN` and tags untagged frames from that MAC with the VLAN, on whatever port they arrive. This is the other way a VLAN can follow a device. It needs no RADIUS, but each device change is a change in the switch's configuration.

| Family | Supported | Limits | How it can be pushed | Sources |
|---|---|---|---|---|
| Zyxel GS1900 | **no** | — | — | [S20b] |
| Zyxel XMG1915 | yes (SWITCHING > VLAN > MAC Based VLAN Setup) | untagged ingress only. Frames are dropped if the VLAN doesn't exist. The table is switch-wide. Size not stated | web UI. SNMP write of the vendor table is **[unverified]**. The CLI is "for Zyxel's support team" only | [S21][S21d] |
| Netgear GS108T v3 | yes (Switching > VLAN > MAC-based VLAN) | untagged and priority-tagged ingress, all ports, VLAN 1–4093. Size not stated | web UI. The Lite CLI's command list doesn't name MAC VLANs **[unverified]**. SNMP via the private MIB **[unverified]** | [S24][S24d] |
| TP-Link Omada | yes (`mac-vlan mac-address … vlan …`, enabled per port) | untagged and priority-tagged only. **12 entries** on the TL-SG2008 V4 class. Not exposed in the controller's Open API | SSH/Telnet CLI in standalone mode | [S26][S26e][S26d] |
| MikroTik CRS3xx | yes, as switch rules with `src-mac-address` and `new-vlan-id`. Empty `ports` applies the rule on every port | 128–1024 rules depending on model, shared with IGMP/DHCP snooping. Only hardware-switched traffic; traffic to the CPU gets the port's PVID. **Every edit briefly deactivates all switch rules, which "can cause some packet leakage"** | REST API, API, SSH | [S30b][S30d] |
| MikroTik CRS1xx/2xx | yes (`/interface/ethernet/switch/mac-based-vlan`) | up to 1024 entries, but MACs are hashed and colliding MACs can't be loaded | REST API, API, SSH | [S30e][S30f] |
| MikroTik SwOS | **no**. The ACL "Set VLAN ID" works only "if VLAN tag is present" | 32 ACL rules | web UI only. "Writing SwOS configuration" over SNMP is not supported | [S33][S33b] |
| UniFi | only through Virtual Network Override, which needs a UniFi gateway as the router. That rules it out when the appliance is the router | — | — | [S34e] |

Only MikroTik RouterOS has a documented interface the appliance could use to keep such a table in step with its device list. On Zyxel, Netgear and TP-Link, MAC-VLAN entries are something the owner would type in by hand, once per device change. That doesn't meet the "configure once" condition.

### 1.3 What doesn't follow the device

On switches with neither mechanism (GS1900, Netgear Plus class, SwOS, UniFi Flex/Ultra), a port carries one VLAN that someone set by hand. The appliance can still *notice* where each device is through forwarding tables [#20], and it can tell the owner that a device sits on a port of the wrong group. It cannot fix that by itself, except where it can push a port's VLAN (section 2).

## 2. Pushing port settings instead

The alternative to per-device VLANs: the appliance notices a device on a port and sets that port's VLAN (PVID) to the device's group.

- **SNMP.** Q-BRIDGE-MIB makes `dot1qPvid` read-write and `dot1qVlanStaticEgressPorts`/`UntaggedPorts` read-create, and requires them to survive a reboot [S12]. IEEE8021-Q-BRIDGE-MIB has the same objects [S12b]. Datasheet support: GS1900 lists RFC 1493 and no Q-BRIDGE [S20d]. XMG1915 and Omada list RFC 2674 (the older Q-BRIDGE) [S21c][S26e]. Whether any of these accept writes to those objects is **[unverified]** on every model. MikroTik RouterOS limits SNMP writes to identity, scripts and reboot [S30g]. SwOS and UniFi accept no SNMP writes [S33][S34f].
- **CLI over SSH.**
  - TP-Link Omada switches have a full documented CLI (SSH and Telnet) [S26].
  - Netgear GS108T v3 gained an SSH "Lite CLI" in firmware 7.0.9.5. NETGEAR says it does not cover everything the web UI does, and its listed areas include VLANs but not port authentication [S24d].
  - Zyxel says its CLI is for debugging and support only and is undocumented [S20e][S21d].
  - UniFi devices have SSH, but the controller provisions them, and Ubiquiti advises against using it [S34g].
- **Local APIs.**
  - MikroTik RouterOS REST (7.1+): `PATCH` on `/rest/interface/bridge/port/<id>` changes a port. Each request is one command with no transaction, and requests time out at 60 s [S30h].
  - The Omada controller's Open API can set a port's profile and native, tagged and untagged networks (`PATCH …/switches/{mac}/ports/{port}`), and the site's 802.1X settings [S26d].
  - UniFi's official local API (Network 11.0.97) cannot write port profiles or port VLANs. Ports are read-only, and the only port action is a PoE power cycle [S34f].
- **Controller lock-out.**
  - An Omada switch adopted by a controller disables its own web UI and CLI [S26f].
  - An XMG1915 in Nebula cloud mode keeps only a troubleshooting UI. Leaving cloud mode resets it to factory settings [S21e].
  - UniFi devices are configured only through UniFi Network [S34h].

How reliably: for MikroTik and the Omada controller, as reliable as any HTTP API. For SNMP writes and the Netgear Lite CLI, unknown until probed on a unit. For Zyxel, not at all. Pushing PVIDs also has a structural flaw: one VLAN per port means a port with several devices behind it (an unmanaged switch, a docking station) can only serve one group.

## 3. Noticing change

**Device moves.**

- With RADIUS, each Access-Request carries `NAS-Port` or `NAS-Port-Id` (which port) and `Calling-Station-Id` (which device). The switch is identified by `NAS-IP-Address` or `NAS-Identifier` [S1 §3.4, §3.29][S5b]. Accounting adds Start, Stop and Interim-Update with an `Acct-Session-Id`, and Stop carries a termination cause: Lost Carrier (2) when the link drops, Port Reinitialized (21), Admin Reset (6) [S1 §2.1][S5].
  - FreeRADIUS's SQL accounting table stores exactly those fields (`nasipaddress`, `nasportid`, `callingstationid`) [S4b].
  - A move shows up as a new session for the same MAC on another switch or port **[inference]**.
- Accounting support:
  - MikroTik sends it by default, with interim updates off [S30].
  - The datasheets of TP-Link [S26e] and Netgear [S24c] list RADIUS accounting. UniFi profiles have an accounting port [S34b].
  - Which attributes each switch actually sends is **[unverified]** apart from MikroTik's `NAS-Port-Id` [S30i].
- Without RADIUS, the forwarding table (`dot1qTpFdbTable`) gives the port per MAC, by polling only. The MIB defines no notifications [S12][#20].
  - TP-Link has a vendor "new MAC learned" notification "only for certain devices" [S26].
  - MikroTik's `/interface/bridge/host` can be streamed with the API's `listen` **[inference]** [S30j].
- Link up and down traps (RFC 2863 `linkUp`/`linkDown` [S10]) exist on GS1900, XMG1915, GS108T v3, Omada and RouterOS. They are off by default on RouterOS [S20f][S21f][S24][S26][S30k]. SwOS and UniFi send no traps [S33][S34f].

**Hand edits to a switch.**

- There is no standard SNMP notification for "running configuration changed". The standard one exists only in NETCONF (`netconf-config-change`, RFC 6470), and none of these switches speaks NETCONF [S11][S11b]. `entConfigChange` in ENTITY-MIB tracks hardware inventory, not configuration [S13].
- What each family offers instead:
  - MikroTik logs every change under `system,info` with the user and the command, and keeps it in `/system/history` [S30l].
  - UniFi logs "Admin Made Config Changes" and can raise a webhook alarm on it [S34i].
  - Zyxel, Netgear and TP-Link document no config-change trap [S20f][S21f][S24][S26].
- The vendor-neutral method is to read back what the appliance depends on and compare it with what it expects **[inference]**. For the RADIUS design that is little: the RADIUS server entry, 802.1X or MAB enabled on the access ports, and the access-group VLANs present on the trunk. On RouterOS that is `/export`. On Omada it is the CLI `show running-config`. On Zyxel and Netgear it is a downloaded config file (HTTP or TFTP) [S20g][S21g][S24e]. Otherwise SNMP reads of the VLAN tables.

**Factory reset or reboot.**

- `coldStart` means "configuration may have been altered" and `warmStart` means it was not [S9]. Both are on the trap lists of GS1900, XMG1915 and Omada [S20f][S21f][S26].
- A reset switch also stops sending Access-Requests from its access ports, comes back on its default address, and shows a reset `sysUpTime` [#20] **[inference]**.
- RFC 2866's Accounting-On and Accounting-Off mark a switch restarting [S5]. Which of these switches send them is **[unverified]**.

## 4. Applying changes safely

| Family | Running vs saved | Rollback | Sources |
|---|---|---|---|
| Zyxel GS1900 | Apply changes the running config. Save writes it to flash | three config files (running, startup, backup) and dual firmware images. No confirm timer | [S20g] |
| Zyxel XMG1915 | same: "Apply … does NOT save the changes permanently" | Config 1, Config 2 and a Custom Default. No confirm timer | [S21g] |
| Netgear GS108T v3 | **Apply saves to running and startup at once** | none. Only export/import of a text config | [S24e] |
| TP-Link Omada | `copy running-config startup-config` | `checkpoint` and `rollback running-config` "only for certain devices" **[unverified on SG2008]**. Dual configuration. No confirm timer | [S26] |
| MikroTik RouterOS | no save step. Every change is persisted and recorded in `/system/history` with undo | **Safe Mode**: changes are undone if the session ends abnormally (9-minute TCP timeout), limited to the last 100 actions. Scriptable safe mode since 7.18; use over REST **[unverified]** | [S30l][S30m] |
| MikroTik SwOS | web UI only | backup file only | [S33] |
| UniFi | the controller is the source of truth and provisions the device | controller-side only | [S34h] |

The reference model is NETCONF's confirmed commit: the change is reverted unless confirmed within a timeout (600 s by default), and a lost session or a reboot reverts it too [S14]. None of these switches has it.

Closest equivalents:

- **Zyxel and TP-Link:** apply without saving, check that the appliance still reaches the switch and that RADIUS requests still arrive, then save. If the switch is lost, a power cycle brings back the saved configuration **[inference]**.
- **MikroTik:** Safe Mode does the same job automatically, if the appliance can hold a session open.
- **Netgear GS108T v3:** saves on every Apply, so it has no way back except re-importing a config [S24e].

When the appliance (and its RADIUS server) is lost:

- Already-authorised ports keep working until re-authentication. Defaults are 3600 s on GS1900 and Netgear [S20h][S24], and `reauth-period` is configurable on MikroTik [S30].
- RFC 3580 lets the server set the period per device with `Session-Timeout` and `Termination-Action = RADIUS-Request` [S1 §3.17]. That keeps the appliance in control.
- What each switch does on a failed re-authentication with an unreachable server is undocumented, except on MikroTik, which has `server-fail-vlan-id` [S30] **[unverified elsewhere]**.
- The appliance is also the router, so while it is down devices lose the internet and every route between groups anyway. Only traffic within one VLAN on one switch is at stake **[inference]**.
- If the appliance is replaced, the switches need only its RADIUS address and shared secret to be the same.

Two rules for the one-time setup **[inference]**:

1. **Never put MAB on the port the appliance itself is plugged into, or on uplinks between switches or to access points.** Those are trunks with fixed configuration. The switch's own management VLAN must stay reachable whatever RADIUS answers.
2. **Configure in an order that can't lock the owner out.** Create the VLANs and trunks first, then the RADIUS server entry, then MAB on one test port. Check it with a known device, then roll it out to the other access ports.

## 5. Changing a device's group while it is plugged in

- **Standard: CoA.** RFC 5176 lets the server send a CoA-Request to UDP 3799 on the switch. Tunnel attributes in it replace the session's VLAN directly [S7 §3.6]. A Disconnect-Request ends the session, so the switch re-authenticates. FreeRADIUS can originate both [S4c].
- **CoA support per family:**
  - Documented on MikroTik only for PPP and HotSpot. For dot1x sessions it is **[unverified]** [S30n].
  - Not documented for Netgear, TP-Link or UniFi **[unverified]**.
  - FreeRADIUS's own example warns that "not all NAS vendors support this functionality" [S4c].
- **Fallbacks:**
  - A short re-authentication period bounds how long a stale VLAN can last.
  - `ifAdminStatus` down and up, which is read-write in IF-MIB [S10], bounces the link. Support for writing it on each model is **[unverified]**.
  - On MikroTik, the REST API can do the same.
- **DHCP after the change.** A device whose VLAN changes keeps its old address until it renews its lease. A link bounce makes most operating systems ask again, a plain VLAN change does not **[unverified, general practice]**. This argues for bouncing the port, or disconnecting the session, rather than changing the VLAN in place.

## 6. Devices without 802.1X

- MAB exists for exactly these devices: printers, TVs, consoles and IoT devices. They need no supplicant; the switch speaks for them with their MAC [S1 §3.5][S4d].
- The appliance doesn't need 802.1X supplicants anywhere. Every device can be identified by MAB, with EAP as an optional upgrade for devices the owner sets up for it. On TP-Link and MikroTik, 802.1X is tried first and MAB after a timeout. MikroTik's is 3 × `retrans-timeout`, 90 s by default [S30]. TP-Link's controller retries MAB every 30 s [S26c]. **That delay is paid by every device without a supplicant on every link-up.** Where the switch allows "MAB only" on a port (the Omada controller [S26c], MikroTik `auth-types=mac-auth` [S30]), use it.
- **Unknown devices go to Untrusted, not to rejection.** `rlm_files` returns `noop` when no entry matches, so a final `DEFAULT` entry returning the Untrusted VLAN gives every unknown MAC that group [S4e]. That matches the glossary: Untrusted is a state for observing a device, not banning it. No FreeRADIUS document shows this exact pattern **[inference]**.
- **MAB is identification, not authentication.** It trusts the MAC the device claims [S3][S1 §3.5]. A device that copies a trusted device's MAC gets that device's group **[inference]**. The appliance can only narrow this: flag a MAC seen on two ports at once, or a MAC whose DHCP fingerprint changes. 802.1X with certificates is the only real fix, and household devices rarely support it.

## 7. Devices behind an unmanaged switch or an access point

- **On switches that assign one VLAN per port** (MikroTik [S30], older Omada firmware [S26b], GS1900 even with 802.1X [S20]): the first device to authenticate decides the VLAN for everything behind that port.
  - MikroTik can limit the port to the authenticated MAC with the `Mikrotik-Switching-Filter` attribute, on CRS3xx only [S30]. Every other device behind it then gets nothing.
  - Neither outcome is right for a household. Such a port should be a fixed-group port set by the owner, not a MAB port **[inference]**.
- **On switches with per-MAC authentication** (Netgear MAC-based mode [S24], newer Omada [S26c], UniFi "Multiple Credentials" [S34]): each device behind an unmanaged switch is authenticated separately. Different VLANs per MAC on one port is what the vendors describe, and it is **[unverified]** on hardware. It is also exactly the behaviour UniFi has fixed bugs in recently [S34c].
- **Access points need trunk ports**, not MAB. Wi-Fi devices get their group from the AP: an OpenWrt AP with hostapd's `dynamic_vlan` reads the same RFC 3580 attributes from the same RADIUS server [S15]. Per-SSID or per-client VLANs on Wi-Fi are outside this issue.

## 8. What this means for wrenway

1. **Rely on MAB with a RADIUS-assigned VLAN, served by FreeRADIUS on the appliance.**
   - The appliance's device list generates the FreeRADIUS `users` file, or answers via a module, keyed on the normalised `Calling-Station-Id`. Each known MAC gets the VLAN of its access group. Every other MAC gets the Untrusted VLAN.
   - The switch is configured once, by the owner or an agent following instructions: the access-group VLANs on the trunk, the appliance as RADIUS server, MAB ("MAB only" where offered) on the access ports, and per-MAC mode where offered. After that the appliance never writes to the switch.
   - Moving a device to another group changes only the appliance. The change takes effect on the device's next authentication, sped up by CoA or a Disconnect where the switch supports it, or by a short `Session-Timeout`.
2. **Use RADIUS traffic as the location feed.** Access-Requests and accounting give switch, port and MAC per device. Keep forwarding-table polling from [#20] for switches without RADIUS and as a cross-check.
3. **Read back, don't trust.** Periodically compare what the appliance depends on (RADIUS server entry, MAB on access ports, VLANs on the trunk) with what the switch reports. Flag differences to the owner instead of fixing them silently. A `coldStart`, a reset `sysUpTime`, or a switch that stops sending RADIUS requests are the cues to check.
4. **Fall back by switch class:**
   - **RADIUS-capable with per-MAC mode** (Netgear GS108T v3, newer Omada, UniFi Lite/Standard/Pro): full behaviour, including several devices behind one port **[unverified until tested]**.
   - **RADIUS-capable, one VLAN per port** (MikroTik RouterOS, older Omada): full behaviour on ports with one device. Ports with an unmanaged switch or AP behind them become fixed-group ports.
   - **MikroTik RouterOS without RADIUS:** the appliance can keep a MAC-to-VLAN rule set in step over the REST API, accepting the brief leak on every edit and the rule limit. It is a second-best option, since RouterOS has the RADIUS route anyway.
   - **MAC-VLAN table but no API** (Zyxel XMG1915; Netgear and Omada without RADIUS): the owner could enter devices by hand. That is not "configure once", so the honest offer is fixed-group ports.
   - **Neither** (Zyxel GS1900, Netgear Plus class, MikroTik SwOS, UniFi Flex/Ultra): each port carries one group set by the owner. The appliance shows which devices sit on a port of another group and tells the owner. Separation inside one VLAN on one switch then depends on that placement **[inference]**.
5. **Recommend hardware with the RADIUS route** when the owner asks what to buy. Among the families in scope, the cheapest with MAB and RADIUS VLANs are Netgear GS108T v3, TP-Link Omada L2 switches, MikroTik CRS3xx on RouterOS, and UniFi Lite.
6. **Test on hardware before promising.** The open points that decide the user experience:
   - per-MAC VLANs on one port (Netgear, Omada, UniFi);
   - the MAB format Netgear sends;
   - what happens when RADIUS is unreachable;
   - CoA support for 802.1X sessions;
   - whether a VLAN change without a link bounce makes devices renew DHCP.

## Sources

Standards and specifications

- [S1] RFC 3580, IEEE 802.1X RADIUS Usage Guidelines (§2.1 termination causes, §3.4 NAS-Port, §3.5 Service-Type, §3.17 Session-Timeout, §3.20–3.21 Called/Calling-Station-Id format, §3.29 NAS-Port-Id, §3.31 VLAN assignment, §6 Tunnel-Type 13). <https://www.rfc-editor.org/rfc/rfc3580>
- [S2] RFC 4675, RADIUS Attributes for VLAN and Priority Support (§1.3 per-port granularity and unsupported attributes, §2.1 Egress-VLANID, §2.3 Egress-VLAN-Name). <https://www.rfc-editor.org/rfc/rfc4675>
- [S3] RFC 2865, RADIUS (§5.6 Service-Type, Call Check). <https://www.rfc-editor.org/rfc/rfc2865#section-5.6>. RFC 2868 (§3.2 Tunnel-Medium-Type 802 = 6). <https://www.rfc-editor.org/rfc/rfc2868>
- [S5] RFC 2866, RADIUS Accounting (§5.1 Acct-Status-Type incl. Accounting-On/Off, §5.5 Acct-Session-Id). <https://www.rfc-editor.org/rfc/rfc2866>. [S5b] RFC 2869 (§2.1 Interim-Update, §5.17 NAS-Port-Id). <https://www.rfc-editor.org/rfc/rfc2869>
- [S6] IEEE 802.1, IEEE8021X-PAE-MIB as published with IEEE Std 802.1X-2020 (virtual ports, `virtualPortsImplemented`). <https://www.ieee802.org/1/files/public/MIBs/IEEE8021X-PAE-MIB-202002181507Z.mib>. The standard's text was not consulted.
- [S7] RFC 5176, Dynamic Authorization Extensions to RADIUS (§2.3 UDP 3799 and codes, §3 session identification, §3.2 Authorize Only, §3.6 tunnel attributes in CoA, §6.1 trust). <https://www.rfc-editor.org/rfc/rfc5176>
- [S9] RFC 3418, SNMPv2-MIB (§2 coldStart, warmStart). <https://www.rfc-editor.org/rfc/rfc3418>
- [S10] RFC 2863, The Interfaces Group MIB (§6 linkUp/linkDown, ifAdminStatus read-write). <https://www.rfc-editor.org/rfc/rfc2863>
- [S11] RFC 6470, NETCONF Base Notifications (§2.2 netconf-config-change). <https://www.rfc-editor.org/rfc/rfc6470#section-2.2>. [S11b] No IETF SNMP notification for configuration change was found in RFC 3418, 2863, 4188 or 4363.
- [S12] RFC 4363, Q-BRIDGE-MIB (§5: dot1qPvid read-write, dot1qVlanStaticEgressPorts/UntaggedPorts read-create, persistence, no notifications). <https://www.rfc-editor.org/rfc/rfc4363>. [S12b] IEEE8021-Q-BRIDGE-MIB (2022-11-08). <https://www.ieee802.org/1/files/public/MIBs/IEEE8021-Q-BRIDGE-MIB-202211080000Z.mib>
- [S13] RFC 6933, Entity MIB v4 (entConfigChange covers inventory tables). <https://www.rfc-editor.org/rfc/rfc6933#section-3>
- [S14] RFC 6241, NETCONF (§8.4 confirmed commit, 600 s default). <https://www.rfc-editor.org/rfc/rfc6241#section-8.4>

Projects

- [S4] FreeRADIUS 3.2.9, `raddb/policy.d/canonicalization` (`rewrite_calling_station_id`). <https://github.com/FreeRADIUS/freeradius-server/blob/release_3_2_9/raddb/policy.d/canonicalization>. [S4b] SQL accounting schema and queries. <https://github.com/FreeRADIUS/freeradius-server/blob/release_3_2_9/raddb/mods-config/sql/main/sqlite/schema.sql>, <https://github.com/FreeRADIUS/freeradius-server/blob/release_3_2_9/raddb/mods-config/sql/main/sqlite/queries.conf>. [S4c] `sites-available/originate-coa`. <https://github.com/FreeRADIUS/freeradius-server/blob/release_3_2_9/raddb/sites-available/originate-coa>. [S4d] FreeRADIUS wiki, Mac-Auth guide (last edited 2016). <https://wiki.freeradius.org/guide/Mac-Auth>. [S4e] `rlm_files.c` (returns noop when no entry matches) and `man/man5/users.5`. <https://github.com/FreeRADIUS/freeradius-server/blob/release_3_2_9/src/modules/rlm_files/rlm_files.c>, <https://github.com/FreeRADIUS/freeradius-server/blob/release_3_2_9/man/man5/users.5>. Dictionaries: `share/dictionary.rfc2868`, `dictionary.rfc3580`, `dictionary.rfc4675`.
- [S15] hostapd, `hostapd.conf` (`dynamic_vlan`, `radius_das_port`) and `wired.conf`. <https://w1.fi/cgit/hostap/plain/hostapd/hostapd.conf>, <https://w1.fi/cgit/hostap/plain/hostapd/wired.conf>

Vendors

- [S20] Zyxel, GS1900 Series User's Guide V2.80 Ed1 (§30.4 802.1X, §20.3 Guest VLAN, ch. 20 VLAN). <https://download.zyxel.com/GS1900-48HPv2/user_guide/GS1900-48HPv2_V2.80_Ed1.pdf>. V2.90 Ed2 has the same chapters. <https://download.zyxel.com/GS1900-48HPv2/user_guide/GS1900-48HPv2_V2.90_Ed2.pdf>. [S20b] Zyxel Community, staff replies: no MAC-based VLAN or dynamic VLAN (2022) <https://community.zyxel.com/en/discussion/comment/41608/>, no dynamic VLAN with 802.1X (2024) <https://community.zyxel.com/en/discussion/comment/63407>, no configurable host mode (2025) <https://community.zyxel.com/en/discussion/33665/802-1x-on-g1900-series-with-multiple-client-on-same-port>. [S20c] Staff suggestion of RFC 3580 attributes, unresolved (2025). <https://community.zyxel.com/en/discussion/comment/81044/>. [S20d] GS1900 series features page (MIB list). <https://www.zyxel.com/dk/da/products/switch/gs1900-series/features>. [S20e] Staff: CLI is for internal debug only (2018). <https://community.zyxel.com/en/discussion/6861/gs1900-8-switch-cli-reference-guide>. [S20f] User's Guide §32.3 SNMP traps. [S20g] User's Guide Table 12, §33.3–33.5 configuration files. [S20h] User's Guide §30.4.3 re-authentication defaults.
- [S21] Zyxel, XMG1915 Series User's Guide V4.80 Ed1 (no 802.1X chapter, §48.7 MAC Based VLAN, §54 RADIUS for login and system accounting). <https://download.zyxel.com/XMG1915-10E/user_guide/XMG1915-10E_V4.80_Ed1.pdf>. [S21b] Staff: no 802.1X (2025). <https://community.zyxel.com/en/discussion/28153/xmg1915-10e-eapol-packet-dropped>. [S21c] XMG1915 datasheet. <https://static.us.zyxel.com/pdf/2024/switch/ds_XMG1915-10EP.pdf>. Staff: XMG1915 has no RADIUS port authentication (2024). <https://community.zyxel.com/en/discussion/23162/which-switch-models-do-not-support-radius-ncas-on-ncc>. [S21d] Staff: CLI is support-only (2025). <https://community.zyxel.com/en/discussion/29973/xmg1915-10ep-cli-command-list>. [S21e] User's Guide §1.1.1 and §20 NebulaFlex modes. [S21f] User's Guide §26 SNMP traps. [S21g] User's Guide §4.6, §60 configuration files.
- [S24] NETGEAR, GS108Tv3/GS110TPv3/GS110TPP User Manual 202-12767-01, Nov 2024 (802.1X, MAB, VLAN assignment, guest and unauthenticated VLANs, MAC-based VLAN, SNMP, traps). <https://www.downloads.netgear.com/files/GDC/GS108Tv3/GS108Tv3_GS110TPv3_GS110TPP_UM_EN.pdf>. [S24b] The same manual, 202-11992-05, May 2021, read from a retailer-hosted copy. <https://cdn.fusionplus.net/documents/fusion/fus_792043_manual.pdf>. [S24c] GS108Tv3/GS110TPv3 data sheet. <https://www.downloads.netgear.com/files/GDC/GS108Tv3/GS108Tv3_GS110TPv3_DS.pdf>. [S24d] NETGEAR KB, firmware 7.0.9.5 (SSH, Lite CLI) <https://kb.netgear.com/000064623/>; Lite CLI scope <https://kb.netgear.com/000064429/>; Lite CLI command areas <https://www.netgear.com/hub/business/smart-switch-lite-cli/>. [S24e] Manual 2024, p. 22 (Apply saves to running and startup), pp. 446–456 (text configuration export and import).
- [S25] NETGEAR, MS305E/MS308E User Manual 202-12755-01 and data sheet. <https://www.downloads.netgear.com/files/GDC/MS305E/MS305E_MS308E_UM_EN.pdf>, <https://www.downloads.netgear.com/files/GDC/MS305E/MS305E_MS308E_DS.pdf>. [S25b] NETGEAR, Plus Switches User Manual 202-11700-06 and GS105E/GS108E data sheet. <https://www.downloads.netgear.com/files/GDC/GS105EV2/WebManagedSwitches_UM_EN.pdf>, <https://www.downloads.netgear.com/files/GDC/Switches/GS105E_GS108E_DS.pdf>
- [S26] TP-Link, CLI Reference Guide for Managed Switches, 1900002754 REV1.1.0, April 2026 (ch. 21 MAC VLAN, ch. 71–72 RADIUS and 802.1X, §5.6 and §5.32–5.34 config save and rollback, §19.5–19.7 MAC notification, §90 SNMP). <https://static.tp-link.com/upload/manual/2026/202604/20260423/1900002754_Managed%20Switch_Multi-model_CLI.pdf>. [S26b] TP-Link, Configuring 802.1X VLAN Assignment and MAB (MAB format, port-based restriction). <https://www.omadanetworks.com/en/configuration-guides/configuration_guide_for_802_1x_vlan_assignment_and_mab/>. [S26c] Omada, How to build an 802.1X access authentication system using switches in Omada Controller. <https://support.omadanetworks.com/sg/document/12898/>. How to configure 802.1X VLAN Assignment on Omada Controller. <https://support.omadanetworks.com/en/document/13239/>. [S26d] Omada Open API specification (`dot1x`, switch ports, `macFormat`). <https://use1-omada-northbound.tplinkcloud.com/v3/api-docs>. [S26e] TP-Link, Smart Switches datasheet (TL-SG2008 V4 class: MAC VLAN 12 entries, 802.1X, MAB, RADIUS accounting, MIBs). <https://static.tp-link.com/upload/product-overview/2023/202301/20230116/SDN%20Smart%20Switch(20230113).pdf>. [S26f] Omada, What to do when an Omada switch becomes disconnected (local UI and CLI disabled when adopted). <https://support.omadanetworks.com/us/document/134021/>
- [S30] MikroTik, Dot1X (server properties, mac-auth, `radius-mac-format`, VLAN assignment, reject/guest/server-fail VLANs, accounting, shared-medium note). <https://manual.mikrotik.com/docs/authentication-authorization-accounting/dot1x>. [S30b] Marvell Prestera switch chip features (switch rules, `new-vlan-id`, rule limits per model, packet leakage on edits). <https://manual.mikrotik.com/docs/bridging-and-switching/marvell-prestera-switch-chip-features>. [S30c] Bridging and switching (hardware offload per chip). <https://manual.mikrotik.com/docs/bridging-and-switching/bridging-and-switching>. [S30d] Same as [S30b], "MAC-Based VLAN Configuration". [S30e] `/interface/ethernet/switch/mac-based-vlan`. <https://manual.mikrotik.com/docs/cli-reference/interface/ethernet/switch/mac-based-vlan>. [S30f] CRS1xx/2xx series switches examples, "MAC Based VLAN" (hash collisions). <https://manual.mikrotik.com/docs/bridging-and-switching/user-guides/crs1xx-2xx-series-switches-examples>. [S30g] SNMP (write limits, traps). <https://manual.mikrotik.com/docs/diagnostics-monitoring-and-troubleshooting/snmp>. [S30h] REST API. <https://manual.mikrotik.com/docs/developer-guides/rest-api>. [S30i] RouterOS 7.2 changelog (NAS-Port-ID in dot1x Access-Request). <https://download.mikrotik.com/routeros/7.2/CHANGELOG>. [S30j] API (`listen`). <https://manual.mikrotik.com/docs/developer-guides/api>. [S30k] Same as [S30g], "Receive traps". [S30l] Configuration management (history, undo, Safe Mode, export) and Log ("Find out who changed the configuration"). <https://manual.mikrotik.com/docs/getting-started/configuration-management>, <https://manual.mikrotik.com/docs/diagnostics-monitoring-and-troubleshooting/log>. [S30m] Console, Safe Mode; RouterOS 7.18 changelog (scriptable safe mode). <https://manual.mikrotik.com/docs/management-tools/console>, <https://download.mikrotik.com/routeros/7.18/CHANGELOG>. [S30n] RADIUS (incoming CoA and Disconnect). <https://manual.mikrotik.com/docs/authentication-authorization-accounting/radius>
- [S33] MikroTik, SwOS overview and CSS610 manual (web-only management, no 802.1X, ACL "Set VLAN ID … if VLAN tag is present", SNMP read-only, no traps). <https://manual.mikrotik.com/docs/bridging-and-switching/swos>, <https://manual.mikrotik.com/docs/bridging-and-switching/swos/css610>. [S33b] SwOS for CRS3xx/CSS326. <https://help.mikrotik.com/docs/spaces/SWOS/pages/76415036>
- [S34] Ubiquiti, MAC-Based VLAN Assignment Using 802.1x in UniFi Network (port modes, MAC format). <https://help.ui.com/hc/en-us/articles/115004589707-MAC-Based-VLAN-Assignment-Using-802-1x-in-UniFi-Network>. [S34b] Configuring a RADIUS Server in UniFi (RADIUS-assigned VLAN, accounting). <https://help.ui.com/hc/en-us/articles/360015268353-Configuring-a-RADIUS-Server-in-UniFi>. [S34c] UniFi Switch release notes (fallback VLAN, MAB and VLAN-assignment fixes, 7.2–7.6). <https://community.ui.com/rss/releases/UniFi-Switch/f5882c6b-e77f-45c1-b019-68fd20000c31>. [S34d] UniFi datasheets ("802.1X Control" per model). <https://techspecs.ui.com/unifi/switching/usw-flex>, <https://techspecs.ui.com/unifi/switching/usw-lite-8-poe>. [S34e] Creating Virtual Networks (VLANs) (Virtual Network Override needs a UniFi gateway). <https://help.ui.com/hc/en-us/articles/9761080275607-Creating-Virtual-Networks-VLANs>. [S34f] UniFi Network API 11.0.97 OpenAPI specification (ports read-only). <https://developer.ui.com/network/v11.0.97/openapi.json>. SNMP Monitoring in UniFi Network (no traps). <https://help.ui.com/hc/en-us/articles/33502980942615-SNMP-Monitoring-in-UniFi-Network>. [S34g] Connecting to UniFi with Debug Tools (SSH). <https://help.ui.com/hc/en-us/articles/204909374-Connecting-to-UniFi-with-Debug-Tools-SSH>. [S34h] Self-Hosting UniFi (devices keep the last configuration when the controller is offline). <https://help.ui.com/hc/en-us/articles/34210126298775-Self-Hosting-UniFi>. [S34i] UniFi System Logs and SIEM Integration. <https://help.ui.com/hc/en-us/articles/33349041044119-UniFi-System-Logs-SIEM-Integration>. Alarm Manager. <https://help.ui.com/hc/en-us/articles/27721287753239>. help.ui.com refused direct fetches, so these articles were read through the help center's public article API.
