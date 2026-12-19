# NWA50AX PRO · reboot and RADIUS on WPA2-PSK

Hardware test for #249 on one **NWA50AX PRO, V7.10(ACGE.4)**.

| Question | Result | Observation |
| --- | --- | --- |
| Does reboot discard an unsaved change? | **Yes** | The description disappeared. Every byte of the startup file after the timestamp matched. |
| Does a change saved with `write` survive? | **Yes** | The second description survived in running and saved state. |
| Does RADIUS accept or reject a PSK client? | **Not shown** | Neither responder logged an Access-Request. No accept or reject was sent. |
| Does a PSK client get its RADIUS-assigned VLAN? | **Not shown** | With MAC authentication on, the client never reached an authenticated session. |
| Can a PSK SSID bridge to a static VLAN? | **Yes** | The router received the client's DHCP requests on its VLAN 20 interface. |

## Reboot evidence

The [reboot transcript](nwa50ax-pro-radius-and-reboot/reboot.txt) begins
with SSH's forced password change. The session ended on success. A fresh
SSH connection with the temporary password reached `Router>` and showed
standalone mode. No web setup was needed. Both reboots retained this password
and the SSH host key. The only web use was signing in to download
`startup-config.conf` through the file manager and signing out.

After `enable` and `configure terminal`, each trial entered
`wlan-ssid-profile default`, set a description and used `exit`.
The first used `description TrialUnsaved`. The running configuration changed,
while the startup download still matched the original byte for byte.
`reboot` took effect immediately. SSH returned after 90 seconds of polling.
The running description was gone. Only the first line of the startup file,
`! saved at`, had changed.

The second used `description TrialSaved`, then `write` and `reboot`.
SSH returned after 93 seconds. Both files retained the description.
The startup export had a new timestamp and had lost a separate
`manager ap login-ip` line. All other lines were byte-identical to the
post-write export. Compare specific settings across boots. Each polling
loop had a 220-second deadline.

## RADIUS and client evidence

The [CLI transcript](nwa50ax-pro-radius-and-reboot/radius.txt) records
the commands and selected readbacks. The [client transcript](nwa50ax-pro-radius-and-reboot/client.txt)
aligns the trial names below with NetworkManager exits, kernel events,
router bridge entries and timestamped DHCP observations. Times are UTC.
The test used one temporary client MAC and a single test network name.
From the first 5 GHz control onward the client was pinned to slot 2's BSSID.

A user-space responder on the wired host listened on UDP 38127 and later
also 1812. It matched the test MAC in Calling-Station-Id or User-Name.
The reject trials armed Access-Reject. The accept trials armed Access-Accept
with Tunnel-Type 13, Tunnel-Medium-Type 6 and Tunnel-Private-Group-ID 20.
The trial names describe the intended reply. Both logs stayed empty.
After the responders stopped, test datagrams from the router reached the
same host and ports. That checks inbound UDP from the router only.

| Trial | AP configuration | Observed |
| --- | --- | --- |
| reject1 | Slot 1, LabPSK with per-profile server, default MAC method (local) | Timed out |
| reject2 | Added global server and `aaa authentication LabAuth group radius`, selected LabAuth | Timed out |
| base | Slot 2, LabBase and LabControl, PSK alone, VLAN 1 | Associated, obtained a lease |
| reject3 | Slot 2 switched to LabWiFi and LabPSK, both server settings | Authentication timed out |
| reject4 | Per-profile server deactivated, global RADIUS method retained | Timed out |
| accept1 | Slot 2 back on LabBase, LabControl with LabAuth and MAC authentication | Timed out |
| control2 | Same profile after `no mac-auth activate` | Associated, obtained a lease |
| accept2 | Global port 1812, MAC authentication enabled again | Authentication timed out |
| accept3 | Added per-profile server on 1812 too | Timed out |
| static20 | Disabled per-profile server and MAC authentication, set `vlan-id 20` | Associated, DHCP observed on VLAN 20, no lease within the test |

NetworkManager exit 3 means the 25-second wait expired. Exit 4 was an
activation failure after association during the static VLAN trial.
Scans sometimes lost the test network with MAC authentication enabled,
although `show wlan slot2 detail` still reported WPA2-PSK. The AP showed
`MAC_auth: yes`, method LabAuth, and `show aaa authentication LabAuth`
listed only radius. The station list remained empty during the MAC-auth
checks. A client timeout cannot establish a RADIUS rejection.

Bridge entries can outlast an association. VLAN 1 remained in the table
during later failures. The static VLAN test produced a new VLAN 20 entry
and four distinct DHCP packets on `lan.20` matching the test client's
hardware address. The station display had no VLAN field. To prove dynamic
assignment, leave the SSID at VLAN 1, observe a matching Access-Request and
Access-Accept assigning 20, then observe fresh client traffic on `lan.20`.
A matched Access-Reject preventing a connection that otherwise succeeds
would demonstrate rejection. Neither exchange happened on this build.

## 802.11r leaves a WPA2-PSK network open

Found later, on both lab units on `V7.10(ACGE.4)`, while testing the driver (#251). Nothing below is
a captured transcript; it is what the tests showed.

- In a WPA2-PSK security profile, `dot11r activate` and `dot11r mob-domain-id 22354` were taken
  with no error.
- After `write` and a reboot the SSID beaconed as an open network, with no RSN element, and a
  client with no password associated.
- `show wlan-security-profile <name>` printed `Security: wpa2` throughout. In `show running-config`
  the profile had lost its `mode wpa2` line, and its `encrypted-wpa-psk` line wasn't reliably
  there either.
- The running configuration shows one `dot11r` line at a time: setting `mob-domain-id` after
  `activate` hides `activate`, and the other way round, so which of them is in effect can't be told
  from it.
- `no dot11r activate` and a reboot did not bring the security back. Sending `mode wpa2` and
  `wpa-psk <key>` again, then `write`, brought WPA2-PSK back at once, with no reboot: an open
  association then timed out, and a PSK client reached the router and the internet.

No Zyxel document found gives an order of commands that keeps the security (the CLI Reference
Guide for this family couldn't be read). So the driver offers no 802.11r on this model, never sends
a `dot11r` line, never takes `show wlan-security-profile` as proof of security (the profile's lines
in `show running-config` must have `mode wpa2` and `encrypted-wpa-psk`, and no `dot11r` line), and
sends `mode wpa2` and `wpa-psk` last of any change to a security profile.

## Cleanup

- The AP's forced password change and the saved description were the only
  trial changes persisted. Radio, SSID, security, AAA and RADIUS trials ran
  without `write`. [Reset and verification](nwa50ax-pro-radius-and-reboot/reset.txt)
  used `apply /conf/system-default.conf` and `write`. Both slots returned to
  the default profile, the wizard reported default and a fresh SSH login
  with the label password required a change again. No new password was
  entered. Firmware was unchanged. The AP retained its automatic
  `lastgood.conf` from the last boot, separate from the reset startup file.
- No router or switch configuration changed. The router supplied read-only
  observations and two UDP path checks. Both responders stopped.
- Wired HTTPS worked before and after borrowing the card. The separate
  in-memory NetworkManager profile disabled autoconnect and IPv6, ignored
  automatic routes and DNS, and used never-default, route metric 30000 and
  a dedicated routing table. All 986 route checks to the router and AP used
  the wired interface. The original profile was restored and verified by
  UUID and connected state. The temporary profile was deleted.

The transcripts are selected excerpts. Secrets and identifiers are omitted
or replaced. Repeated radio setup lines are condensed. Startup comparisons
were made in memory before scrubbing. No raw configuration exports are included.
