# A GS108T v1's real web pages

The pages of a real GS108T v1's web UI, as it served them over HTTP, one folder per firmware
version the driver was tested on. The driver's tests read them (`gs108t/src/pages.rs`), so the
driver is held to the switch's own markup, tables and forms (#257). Each was fetched with a GET,
signed in through its own login form.

Each page is as the switch sent it, its body alone, but for what would identify a unit: its own
hardware address is `02:00:00:00:00:48`, the others it shows `02:00:00:00:00:11` to `…:18`, its
addresses are in `192.0.2.0/24`, and the router's SNMP community is `routercommunity1`.

## `3.0.4.7`

A GS108T v1, firmware `3.0.4.7`, during the lab trial of #257.

`factory/`, at its factory settings (port-based VLANs, management VLAN 0 on DHCP, SNMP off):

| File | What it is |
|---|---|
| `login.html` | The public login form (`login.cgi`: `password`, `rtime`). |
| `login-reply.html` | The answer to a right password: on to `index.html`. |
| `login-wrong.html` | The answer to a wrong one: the login form again, saying so. |
| `sysInfo.html` | System information: its hardware address and firmware version. |
| `vlanConfiguration.html` | The VLAN mode (`switchpage.cgi`) and the VLAN table (`vlanconfig.cgi`). |
| `membership.html` | The members of each VLAN (`membership.cgi`). |
| `portPvidSettings.html` | Each port's PVID (`setpvid.cgi`). |
| `changePassword.html` | The password form (`password.cgi`). |
| `communityConfigurationBasic.html` | The SNMP stations (`snmpset.cgi`), none. |
| `managementIp.html` | Its address, DHCP and management VLAN (`dhcp.cgi`). |
| `dynamic_addr.html` | The forwarding table, the wiring the driver works the port roles out from. |
| `deviceReboot.html` | Device Reboot (`restart.cgi`, `confirm`): it restarts on every change kept. |
| `factoryDefault.html` | Factory Defaults (`restored.cgi`). |

`set-up/`, the same pages as an adoption that moved its management to VLAN 99 left it: 802.1Q,
VLAN 1 untagged on every port, VLANs 10 to 99 tagged on its uplink, the router as its SNMP station,
and management VLAN 99 (which changes nothing on the wire, so adoption no longer sets it).
`restart-reply.html` is the answer to Device Reboot.

## Another firmware version

Capture the same pages from a unit on it, at its factory settings and once adopted, replace the
addresses and community as above, put them in a folder of their own, and run the driver's tests
against them before adopting one on that version is confirmed.
