# A Zyxel NWA's real CLI sessions

What a real NWA50AX PRO's SSH CLI answered, one folder per firmware version the driver was tested
on. The driver's tests read them (`src/tests.rs`): every prompt, every error line and every answer
the driver reads is held to them, and so is every command it sends. The fake unit
(`crates/fakes/src/zyxel_nwa.rs`) starts from the captured factory configuration.

Each file is a session as the unit printed it: a command line, its answer, then the prompt it
came back to. Nothing identifies a unit: every password, encrypted password and pre-shared key is
`REDACTED`, names are made up, addresses are in `192.0.2.0/24`, and the NTP server is
`example.com`. One placeholder hides a factory setting: `manager ap login-ip 192.0.2.3` stands for
the factory's own login address, which is a public one. While it has a login address, whatever it
is, the unit holds every Wi-Fi client at its login page: no unicast DNS, HTTP or HTTPS reaches the
wire. So the driver removes it (`manager ap no login-ip`).

## `v7.10-acge.4`

An NWA50AX PRO, firmware `V7.10(ACGE.4)`, standalone (never in Nebula), over SSH, during the
hardware trial (#249, #250).

| File | What it is |
|---|---|
| `first-login.txt` | The first sign-in with the password on its label: the forced password change, before any prompt. |
| `privilege.txt` | `Router>`, `enable`, `Router#`, `configure terminal`, and `show running-config` refused outside configure mode. |
| `factory-running.txt` | `show running-config` at its factory settings: the `default` network on both radios, with NAT. |
| `factory-network.txt` | The `show` commands the driver reads at its factory settings: version, management VLAN, Nebula and cloud status, wizard status. |
| `login-ip.txt` | Its login address removed, in configure mode. Written from the lab's notes, not as the unit printed it: the command was taken, its line was gone from `show running-config` at once, Wi-Fi clients were free with no restart, and after `write` it stayed gone across a restart. `no manager ap login-ip` is a parse error. |
| `ssid.txt` | An SSID profile's name set and read back. Written from the lab's notes: `ssid` takes the rest of its line as the name, quotes and backslashes included (`ssid "Crimson Grove"` was broadcast with its quotes), and `show running-config` shows it the same way. |
| `lockout.txt` | Its sign-in locked after too many wrong passwords (`users retry-count 5`, the lockout period shortened to 1 minute for the run, then set back to 30). Written from the lab's notes, not as the unit printed it, in three parts. First, one OpenSSH connection given wrong passwords: refused while `password` and `keyboard-interactive` are still offered, until the refusal that reaches the limit, after which that connection is offered `publickey` alone. Second, a new connection while it is locked: the line `Not allowed at this time` where its `SSH-2.0-…` banner should be, then closed. Third, a later connection while it is locked: offered `publickey` alone. |
| `command-help.txt` | `?` in configure mode: the commands it takes. |
| `profile-help.txt` | `?` in a security profile and an SSID profile: their settings. |
| `psk-and-radius.txt` | A trial's own profiles, a WPA2 network bridged onto a static VLAN (`data-forward localbridge`), and RADIUS VLANs, which didn't work. |
| `before-reset.txt` | `show` commands after the password change and before a reset. |
| `reboot.txt` | After `reboot` with unsaved changes: they are gone; its host key and password stay. |
| `reset.txt`, `reset-after-trial.txt` | A factory reset (`apply /conf/system-default.conf`), and the factory settings it comes back with. |

`show wizard status` gates nothing: its `wizard` field reads `default` after a restart with clients
free, and its `status` reads `default` at the factory and after the forced password change alone,
`hasWizProfile` once its web wizard made profiles, and `notDefault` after other changes. The driver
reads `status` as one sign of factory settings.

**802.11r can leave the network open.** `profile-help.txt` is the unit's own help, which lists
`dot11r activate`, `dot11r ft-over-ds` and `dot11r mob-domain-id`; it is kept as printed, but the
driver never sends a `dot11r` line. On both lab units, in a WPA2-PSK security profile, `dot11r
activate` and `dot11r mob-domain-id 22354` were taken with no error; after `write` and a restart
the network beaconed open, with no RSN element, and a client with no password joined, while `show
wlan-security-profile` still said `Security: wpa2`. Its `show running-config` had lost `mode wpa2`,
`encrypted-wpa-psk` wasn't always there, and it showed one `dot11r` line at a time (setting
`mob-domain-id` after `activate` hid `activate`, and the other way round). `no dot11r activate` and
a restart didn't bring the security back; `mode wpa2` and `wpa-psk` again, then `write`, did at
once. So a network counts as secured by its profile's lines in `show running-config` alone, and
`mode wpa2` and `wpa-psk` go last of any change to a security profile.

**Its lockout says nothing of when it lifts.** OpenSSH tries both `password` and
`keyboard-interactive` on one connection, so one connection can use 2 of the 5 tries; the driver
tries one password by one method per connection. Trying again while it is locked seemed to start
the lockout again: tries every 20 seconds kept it locked for over 80 seconds on a 1-minute
setting, and after 2 minutes with no tries the right password was taken at once. The driver tells
its lockout (`Not allowed at this time`, or no sign-in by password offered) from a refused
password, and never counts it as one.

**Leaving a radio's or a profile's settings is slow.** After `exit` from `config-wlan-slot…`,
`config-wlan-ssid …` or `config-wlan-security …`, the unit sets its radios up again: it prints
unprompted lines such as `Setup 5G 11AX HE160 channel 44`, before and after its prompt, which
takes 10 to 20 seconds to come back. Entering one (`wlan slot2`) took over 5 seconds right after
the unit came back. The driver waits up to 60 seconds for the prompt on entering or leaving one and
skips those lines; the fake unit does the same when told to (`Fault::SlowRadios`,
`Fault::SlowToEnter`).

**Its management stays on the LAN untagged** (#291). The unit has a single management VLAN, tagged
or untagged, and nothing else on it takes untagged frames from its cable. Its help says so:
`manager ap vlan vlan-id <id>` takes `tag` or `untag` alone (`command-help.txt`); `interface` takes
only `<wlan ap interface>` (from the lab's notes); and an SSID profile has only `vlan-id <1..4094>`
and `data-forward localbridge|nat|tunnel` (`profile-help.txt`). With its management moved onto
the Infrastructure VLAN, tagged (`manager ap vlan vlan-id 99 tag`, which leaves `interface vlan99`
with `vlan-id 99 tag`, and `interface lan` joining it), the household Wi-Fi's LAN traffic went out
untagged, but what came back untagged was dropped: a client got no address. `manager ap vlan
vlan-id 1 untag`, unsaved, moved its management back at once; it took its address again by DHCP,
and a client then joined, with an address, DNS and HTTPS. So the driver never sends a
`manager ap vlan` line: the unit stays at `manager ap vlan vlan-id 1 untag`, as at the factory, its
admin sign-in protected by the password the router set, and `save` checks it is still there.

What these never show, the driver's report lists as unproven until a lab run: among others the
commands that turn cloud management and the radios off.

## `v7.12-acge.1`

The same unit after the upgrade to `V7.12(ACGE.1)`, Zyxel's latest firmware on 2026-12-20 (#255),
uploaded over its own FTP server (`ip ftp server`, the `.bin` put in its root), which kept its
settings. Then reset from the CLI and adopted again by the router, which found nothing it didn't
recognise. The unit's own `cloud-firmware check` named only `V7.12(0)` as its latest.

| File | What it is |
|---|---|
| `factory-running.txt` | `show running-config` right after `apply /conf/system-default.conf`: V7.10's factory configuration, line for line. |
| `adopted.txt` | The `show` commands the driver reads, once the router adopted it and started the household Wi-Fi. `show nebula claim status` answers empty fields once cloud management is off. |
| `ftp-upgrade.txt` | What its FTP server answered, over TLS, as the driver put `V7.12(ACGE.0)` on it (#416): sent whole in half a second, and back on that version 100 seconds later, with its settings, password and host key. An upload broken off while it said `firmware verifying...` installed nothing, and it answered no other `STOR` until it was restarted. |
| `iperf.txt` | Its own `iperf3` server (#417), `iperf server` at the privileged prompt, as the router measured 4 seconds each way against it. It takes run after run until Ctrl-C or the end of its session, which it goes with. Then, put together from sessions of their own: a second one started while it stands, and the same command refused in configure mode. |
