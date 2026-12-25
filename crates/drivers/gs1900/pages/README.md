# A GS1900's real web pages

The pages of a real GS1900's web UI, as it served them, one folder per firmware version the driver
was tested on. The driver's tests read them (`gs1900/web.rs`), and the fake GS1900
(`crates/fakes/src/gs1900/web.rs`) serves them, so the driver is held to the switch's own markup
and forms (#210). A test fails for a version on the tested list (`profiles`) without its folder.

Each page is as the switch sent it, its body alone, but for what would identify a unit or a session:
every `XSSID` token is `0123456789ABCDEF0123456789ABCDEF`, and its addresses are in `192.0.2.0/24`.

## `v2.90-aazi.3`

A GS1900-10HP, hardware B1, firmware `V2.90(AAZI.3) | 10/05/2026`, over HTTPS, during the hardware
trial (#156).

| File | What it is |
|---|---|
| `30-change-password.html` | `cmd=30`, the forced password change, every page while the admin password is the factory one. Its script holds the obfuscation (`encode`) the driver copies. |
| `31-password-changed.html` | The answer to its form (`cmd=31`): signed out, to log in again. |
| `2572-communities.html` | `cmd=2572`, the SNMP communities, at the factory: `public` alone. |
| `2573-community-add.html` | `cmd=2573`, the answer to their Add: a name (`comm_name`, 20 characters at most) and an access right (`comm_access`, `0` read-only, checked, or `1` read-write), its form posting `cmd=2575` with `sysSubmit`. |
| `516-ip.html` | `cmd=516`, IPv4 and the management VLAN, by DHCP, VLAN 1. |
| `5888-reboot.html` | `cmd=5888`, the restart form, posting `cmd=5889`. |
| `5889-rebooting.html` | The answer to a restart (`cmd=5889`). **A plain GET of `cmd=5889` restarts the switch too**, and cuts the power to what it feeds: never fetch it to look. |
| `5903-firmware.html` | `cmd=5903`, the firmware upload (#416), `V2.90(AAZI.3)` running: its script posts the form, multipart, to `/cgi-bin/httpupload.cgi` (`cmd=5904`) with `partition`, the running image (`Active`) or the other (`Backup`, checked). |
| `5904-uploading.html` | The answer to the upload: a script that asks `cmd=5911` how it goes, empty at first, then `FlashWriteDone`, 46 seconds later on the real one. |
| `5905-images.html` | `cmd=5905`, the two images, each with its version, and which one boots next; its form posts `cmd=5906`. |
| `5906-image-chosen.html` | The answer to its form (`cmd=5906`). The switch runs the chosen image once it is restarted. |
| `773-poe-ports.html` | `cmd=773`, each port's PoE (#237): a row each, with its checkbox `port`, state, class, power drawn in mW and limit; its form posts `cmd=774` with the ports ticked, by its Edit button's script, without a button. Ports 1 and 2 power access points. |
| `774-poe-port-edit.html` | `cmd=774`, the answer to the list's Edit, port 3 ticked: its form posts `cmd=775` with `portlist`, `state` (`1` Enable, checked, or `0` Disable), `portPriority`, `portPowerMode`, `portRangeDetection`, `portLimitMode` (`0` by class, checked) and `poeTimeRange`, and `portPowerLimit`, which the page's script disables as it loads while the limit is by class, with `sysSubmit`. |
| `775-poe-port-applied.html` | The answer to its form (`cmd=775`): a script back to `cmd=773`. The switch takes the change at once, and its agent shows it in `pethPsePortAdminEnable`, which it refuses to write (`notWritable`). |

Still to capture from this version: the login page (`cmd=0`), and the communities with a second row.

## `v2.90-aazi.4`

The same GS1900-10HP on `V2.90(AAZI.4) | 11/11/2026`, factory reset, over HTTPS (#449): the pages an
adoption uses, `30`, `31`, `2572`, `2573`, `516` and `5889`. They are V2.90(AAZI.3)'s to the letter,
which a test holds them to. Its `5888` and `774` were the same too, `773` but for the power drawn, and
`5903` and `5905` but for the images and which one runs.

## Another firmware version

Capture the same pages from a unit on it, replace the tokens and addresses as above, put them in a
folder of their own, and run the driver's tests against them before the version goes on the tested
list (`profiles`).
