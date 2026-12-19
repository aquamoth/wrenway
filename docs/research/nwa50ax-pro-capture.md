# NWA50AX PRO at factory settings

Capture for #241, part of #239. One **NWA50AX PRO** reported **V7.10(ACGE.4)**,
built 2026-01-12 11:50:12, in both [SSH](nwa50ax-pro-capture/cli/factory-network.txt)
and the [web version query](nwa50ax-pro-capture/web/password-policy.js).
The [firmware research](https://github.com/aquamoth/wrenway/blob/research/nwa50ax-pro-firmware/docs/research/nwa50ax-pro-firmware.md#for-the-capture-task)
covers a later release. The observations below apply to this build.

**The unit was left factory reset.** Two driver decisions follow from the
capture. A working connection to Nebula can coexist with standalone operation.
Also, exiting the initial setup wizard would save settings, even if the owner
had entered nothing.

## Discovery

- [HTTP](nwa50ax-pro-capture/redirect.http) redirected to HTTPS with status
  301. [HTTPS](nwa50ax-pro-capture/login-headers.http) served the
  [login page](nwa50ax-pro-capture/login.html) and
  [English strings](nwa50ax-pro-capture/language_panel.js) without sign-in.
  Both title and model field say `NWA50AX PRO`. The page enables the
  device-label password hint. It contains a hidden Nebula notice. Neither
  that markup nor the asset revision identifies active mode or firmware.
- [SSH](nwa50ax-pro-capture/ssh.txt) advertised a generic Zyxel server.
  The fallback password failed once on SSH and once on the web. Collection
  resumed with the owner-supplied password.
- A single SNMPv3 discovery datagram to UDP 161 returned a socket error
  (`Connection refused`). Factory `show snmp status` reports inactive, port
  161, version none. The CLI exposes SNMP commands despite the model's
  published limitations. No SNMP agent was enabled.

## First sign-in and the wizard (questions 1, 2 and 8)

1. SSH accepted the supplied password before setup and immediately
   [required a new password](nwa50ax-pro-capture/cli/first-login.txt).
   No mode selector or shell appeared before that prompt. The session was
   closed without entering anything. The same challenge returned after reset.
2. The web login form posts URL-encoded fields to `/`. It copies `pwd` to
   `password`, includes `username`, two empty Safari fields and a hidden
   `CSRFToken` matching a `csrftok` cookie. Failure returned **HTTP 200**
   with [Login denied](nwa50ax-pro-capture/login-denied.html) in `show_err_str`.
   Success returned **302** to `ext-js/common/page-store/genie.html`.
   Follow the redirect. Its response body still contained a login template
   with an internal service error string.
3. [The mode selector and reminders](nwa50ax-pro-capture/web/genie.html)
   share one page. The [product flags](nwa50ax-pro-capture/web/zld_product_spec.excerpt.js)
   hide AP controller mode. Standalone Apply navigates to
   [chgpw.html](nwa50ax-pro-capture/web/chgpw.html) with `from=wiz`.
   The [password handler](nwa50ax-pro-capture/web/chgpw.js) sends the new
   administrator password and `tri-mode activate` together with `write=1`.
   Both [command results](nwa50ax-pro-capture/web/password-apply.js) reported
   zero and OK. The policy read gave minimum length 4 and complexity off.
4. After logout and a fresh sign-in with the temporary password, the server
   redirected to `ext-js/common/page-store/wizard.html`. This is the
   [setup wizard](nwa50ax-pro-capture/web/wizard.html), distinct from the
   mode selector. The AP [reported standalone](nwa50ax-pro-capture/cli/before-reset.txt)
   with wizard status default and NETCONF active, including after logout.
   This establishes persistence across sessions before completing setup.
   It leaves discovery enabled.
5. The [wizard Exit handler](nwa50ax-pro-capture/web/wiz_ap.excerpt.js) would
   send `netconf inactivate`, `manager ap ac-discovery disable` and
   `no tri-mode activate` with `write=1`. Neither Exit nor Save was used.
   The [index page](nwa50ax-pro-capture/web/index.html) and linked scripts
   were read directly in the authenticated session.

The [web client](nwa50ax-pro-capture/web/zyFunction.excerpt.js) posts CLI
commands to `/cgi-bin/zysh-cgi` with `filter=js2`, repeated `cmd` fields and
a write flag. Responses are JavaScript assignments to numbered `zyshdata`,
`errno` and `errmsg` variables. The [read-only sample](nwa50ax-pro-capture/web/wizard-read.js)
used `write=0` for version, stations, manager VLAN, WLAN slots, SSID profiles,
security profiles and wizard status, in that order. Treat these as data.
The captures came from HTTP requests following the page scripts.

## CLI and configuration (questions 3, 5 and 7)

- [Privilege transition](nwa50ax-pro-capture/cli/privilege.txt) went from
  `Router>` through `enable` to `Router#`. Here `show running-config` returned
  `% Insufficient privilege`. It worked after `configure terminal`.
- [Factory running configuration](nwa50ax-pro-capture/cli/factory-running.txt)
  includes generated VLAN and LAN interface blocks in addition to the
  [factory file](nwa50ax-pro-capture/config/system-default.conf).
  The [startup file](nwa50ax-pro-capture/config/startup-config.conf) was
  downloaded **after the forced password change, before reset**. Both files
  came from the [file manager's download action](nwa50ax-pro-capture/web/configfile.excerpt.js)
  using GET with category config and a filename. FTP was inactive.
- [Factory services and management](nwa50ax-pro-capture/cli/factory-network.txt)
  include SSH 22, HTTP 80 and HTTPS 443 with forced redirect.
  `show socket listen` returned a parse error. Use
  `show ip http server secure status` for HTTPS and `show snmp status` for SNMP.
- [CLI help](nwa50ax-pro-capture/cli/command-help.txt) and
  [Tab completion](nwa50ax-pro-capture/cli/completions.txt) exposed
  `snmp-server` with v2c and v3 options. The UI hides SNMP.
  [Security profile help](nwa50ax-pro-capture/cli/profile-help.txt) exposes
  `mac-auth activate`, `server-auth 1` and `server-auth 2` as well as PSK
  and FT controls. [Enterprise controls](nwa50ax-pro-capture/web/securityedit.excerpt.js)
  are hidden on this model. No evidence establishes RADIUS VLAN assignment
  on PSK. Help describes syntax only. Profile and schedule inspection left
  the running configuration byte-for-byte unchanged.
- The [software reset](nwa50ax-pro-capture/cli/reset.txt) demonstrated
  separate apply and save. Applying the factory file restored the unique
  default account and removed `tri-mode activate` from running state. The
  startup file still had its previous size and timestamp. Only after `write`
  did its size change from 4885 to 4486 bytes and its timestamp advance.
  `show apply status` reported code 0 and no file applied after CLI apply,
  despite the changed running state. Verify by reading the configuration.
- Help offers `copy running-config startup-config`, `reboot` and an
  `apply` rollback option for file errors. No timed confirmation or automatic
  rollback command appeared. [Scheduled reboot](nwa50ax-pro-capture/web/reboot.excerpt.js)
  is a submode with activation, weekdays and an HH:MM time. It was disabled.
  Power loss and unsaved scheduled reboot behaviour remain untested.

## Wi-Fi, VLANs and stations (questions 4, 6 and 10)

Both [radio slots](nwa50ax-pro-capture/cli/factory-wlan.txt) were active on
one default SSID using enhanced-open security, NAT and VLAN 1. Management
used DHCP on VLAN 1 untagged. Help offered both tag and untag. No VLAN was
changed and no tagged traffic was measured.

**Static VLAN per SSID is configurable in Local Bridge mode.** The
[SSID editor](nwa50ax-pro-capture/web/ssidedit.excerpt.js) exposes IDs
1 through 4094 independently of the security profile and hides the field
under NAT. The [command builder](nwa50ax-pro-capture/web/configCLI.excerpt.js)
sets forwarding, VLAN and security independently. This supports a static
VLAN with PSK in the configuration interface. Traffic was not tested.

**802.11r on PSK remains unverified.** Help offers `mode wpa2`, `wpa-psk`,
`dot11r activate`, `dot11r ft-over-ds activate` and even
`dot11r mob-domain-id` (1–65535). The default security profile was left
unchanged. No PSK profile was applied, and one AP cannot demonstrate
matching beacon domains or a client roaming with FT.

`show wireless-hal station info` returned directly to the prompt. The web
query returned an empty array. The [station fields](nwa50ax-pro-capture/web/showCLI.excerpt.js)
omit VLAN. A populated CLI row remains unverified.

## Discovery traffic and Nebula (questions 9 and 11)

Packet capture required a sudo password, so LLDP and DHCP options 12 and 60
were not observed. The configured fallback address was routed off-link from
the capture host. It was left unqueried to avoid contacting a different device.

The AP reported `mode: standalone`, NETCONF active and claim status `fail`
with reason `Not registered yet`. Cloud status changed from disconnected to
connected while the unit still reported standalone and unregistered. Check
mode and claim separately from connectivity. This capture cannot establish
what reset does to a previously registered AP.

## Changes and final state

The only setup changes were selecting Standalone and saving a temporary
administrator password with the UI's required tri-mode flag. The reset used
`apply /conf/system-default.conf` followed by `write`. No firmware change,
extra configuration, power cycle, reboot or scheduled restart was performed.

After reset the existing SSH session read the factory configuration. Fresh
sessions with the original supplied password reproduced the SSH password
challenge and the web mode page. The verification sessions ended without
submitting setup. Final state was standalone, wizard default, NETCONF active,
unregistered, with the original firmware and factory WLAN settings.

The fixtures omit credentials, cookies and identifying values. Addresses,
hostnames, BSSIDs, Wi-Fi suffix, regulatory region and encrypted secrets
were replaced. Terminal padding, pagination, indentation, line endings
and trailing spaces were normalized. Help transcripts include the CLI's redisplayed
input after `?`. Files named `*.excerpt.js` contain selected source fragments.
