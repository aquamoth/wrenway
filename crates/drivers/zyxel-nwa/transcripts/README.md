# A Zyxel NWA's real CLI sessions

What a real NWA50AX PRO's SSH CLI answered, one folder per firmware version the driver was tested
on. The driver's tests read them (`src/tests.rs`): every prompt, every error line and every answer
the driver reads is held to them, and so is every command it sends. The fake unit
(`crates/fakes/src/zyxel_nwa.rs`) starts from the captured factory configuration.

Each file is a session as the unit printed it: a command line, its answer, then the prompt it
came back to. Nothing identifies a unit: every password, encrypted password and pre-shared key is
`REDACTED`, names are made up, addresses are in `192.0.2.0/24`, and the NTP server is
`example.com`. One placeholder hides a factory setting: `manager ap login-ip 192.0.2.3` stands for
the factory's own login address, which is a public one. That is why the driver moves it to
`192.0.2.1`: until then the unit answers every Wi-Fi client's traffic to that public address with
its own login page.

## `v7.10-acge.4`

An NWA50AX PRO, firmware `V7.10(ACGE.4)`, standalone (never in Nebula), over SSH, during the
hardware trial (#249, #250).

| File | What it is |
|---|---|
| `first-login.txt` | The first sign-in with the password on its label: the forced password change, before any prompt. |
| `privilege.txt` | `Router>`, `enable`, `Router#`, `configure terminal`, and `show running-config` refused outside configure mode. |
| `factory-running.txt` | `show running-config` at its factory settings: the `default` network on both radios, with NAT. |
| `factory-network.txt` | The `show` commands the driver reads at its factory settings: version, management VLAN, Nebula and cloud status, wizard status. |
| `command-help.txt` | `?` in configure mode: the commands it takes. |
| `profile-help.txt` | `?` in a security profile and an SSID profile: their settings. |
| `psk-and-radius.txt` | A trial's own profiles, a WPA2 network bridged onto a static VLAN (`data-forward localbridge`), and RADIUS VLANs, which didn't work. |
| `before-reset.txt` | `show` commands after the password change and before a reset. |
| `reboot.txt` | After `reboot` with unsaved changes: they are gone; its host key and password stay. |
| `reset.txt`, `reset-after-trial.txt` | A factory reset (`apply /conf/system-default.conf`), and the factory settings it comes back with. |

What these never show, the driver's report lists as unproven until a lab run: among others the
commands that turn cloud management and the radios off, move management to a tagged VLAN, and set
802.11r, and how its first-setup wizard is finished for good.
