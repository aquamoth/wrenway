# NWA50AX PRO before sign-in

Partial capture for #241, part of #239. The owner had already signed in once
after a reset. The starting configuration and management mode are unknown.
The HTTPS title and visible model field both say **NWA50AX PRO**. **Firmware
version unknown.** The asset query parameter `v=260112040451` is insufficient
to identify the firmware. Do not mark a firmware version confirmed from this
capture.

## Discovery and authentication

- [HTTP on port 80](nwa50ax-pro-capture/redirect.http) redirected to the same
  host over HTTPS with status 301. [HTTPS on port 443](nwa50ax-pro-capture/login-headers.http)
  returned the [login page](nwa50ax-pro-capture/login.html) and served
  [the English strings](nwa50ax-pro-capture/language_panel.js) without sign-in.
- The page sets `add_pw_tip_str` to `'true'` and displays “See the Device label
  for the default password.” The Nebula notice is present in the markup but
  hidden (`add_site_str` is `'none'`). Neither the hidden notice nor the
  RADIUS and wizard strings in the script establish active mode or capabilities.
- [SSH on port 22](nwa50ax-pro-capture/ssh.txt) reached password authentication.
  The client reported `AuthenticationException: Authentication failed.` No
  shell or command prompt was reached.
- The web form posts URL-encoded fields to `/`. Its script copies `pwd` to
  `password`. The form also includes `username`, two empty Safari fields and
  a hidden `CSRFToken`. The initial GET set a matching `csrftok` cookie.
  With the documented fallback the server returned
  **HTTP 200** and [the login page again](nwa50ax-pro-capture/login-denied.html).
  Check `show_err_str` for `Login denied`. A successful HTTP status alone
  cannot establish a session.
- A single SNMPv3 discovery datagram to UDP 161 produced a socket error
  (`Connection refused`). No SNMP response was received.

The fallback failed once per channel. Collection stopped there. Resuming
requires the device-label password or the current administrator password if
changed. No mode selection, password change, setup, configuration write,
firmware change or reset was performed. The unit was left as found with two
failed sign-in attempts. Factory state remains unverified.

## Questions from the firmware research

The numbers follow [the research checklist](https://github.com/aquamoth/wrenway/blob/research/nwa50ax-pro-firmware/docs/research/nwa50ax-pro-firmware.md#for-the-capture-task).
The statements about documented behaviour below come from that research.
They remain unverified on this unit.

1. SSH was listening as found. Pre-wizard availability, label authentication
   and any forced SSH setup steps remain unknown.
2. Standalone persistence after closing the web session before the wizard
   remains untested.
3. No CLI help was available to check `snmp-server`, `mac-auth activate`,
   `dot11r activate`, `dot11r ft-over-ds` or `server-auth`. The research
   reports no standalone SNMP or RADIUS support on this model.
4. The documents list 802.11r. PSK compatibility, mobility domain and FT
   roaming remain unverified. Only one AP was available.
5. No running or saved configuration, management VLAN, interface, SSID,
   security profile, NETCONF, service or listening socket output was accessible.
6. A static VLAN per SSID is documented independently of PSK security.
   Dynamic per-station VLAN assignment via RADIUS is unsupported according
   to the research. Native VLAN, actual tagging and PSK profile behaviour
   remain untested.
7. The CLI guide describes immediate application and separate persistence
   with `write`. It documents file-error rollback and `schedule-reboot`,
   with no timed confirmation. Neither unsaved changes across a power loss
   nor scheduled reversion were tested.
8. Sign-in uses the form described above. No mode, password, wizard or
   Apply page was reached. Configuration transport remains unknown.
9. Local packet capture lacked permission. LLDP and DHCP options 12 and 60
   remain unknown. The documented fallback address was routed off-link,
   so it was left unqueried to avoid contacting another device.
10. No station output was available to check for VLAN information.
11. Nebula claim status and the effect of reset on a previously registered
    unit remain unknown.

## Fixture handling

The files preserve the response bodies, selected response headers and SSH
identification line. Hostnames, the redirect address and CSRF values were
replaced. Line endings and trailing whitespace were normalized. Request
bodies, cookies and server keys were omitted.
