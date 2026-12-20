# Per-device Wi-Fi keys on the standalone NWA50AX PRO (#302)

**Treat DPPSK as unsupported on stock V7.10(ACGE.4).** Wrenway cannot rely on this AP to identify a device by the key it used. Keep manual address linking. The standalone CLI stores both modes. The vendor excludes this model and we have no demonstrated way to provision usable per-device keys or observe a match. No new association test was run.

## Why the CLI leaves room for doubt

- [Zyxel's model-specific Nebula FAQ](https://community.zyxel.com/en/discussion/27170/why-i-cannot-see-my-nwa50ax-broadcast-the-dppsk-ssid) explicitly includes the PRO in the unsupported models and says a DPPSK SSID stops broadcasting. That December 2024 answer predates patch 4 and does not describe a standalone CLI test.
- The [7.10 series guide](https://download.zyxel.com/NWA50AX_PRO/user_guide/NWA50AX%20PRO_V7.10_Ed1.pdf#page=13) (table 2) lists Personal security modes for this model and excludes security-profile RADIUS and Enterprise settings. The 64-profile figure counts SSID profiles. It gives no DPPSK key limit. [Patch 4 release notes](https://community.zyxel.com/en/discussion/32072/release-note-zyxel-ax-axe-series-access-point-v7-10-patch-4-firmware-has-been-released) identify this build and announce no change to DPPSK support.
- The [standalone command list](../../crates/drivers/zyxel-nwa/transcripts/v7.10-acge.4/command-help.txt) includes `wlan-dppsk-profile`. [Security profile help](../../crates/drivers/zyxel-nwa/transcripts/v7.10-acge.4/profile-help.txt) offers `dppsk` and `dppsk-radius`. Neither capture shows the radio advertising such a network or accepting two different keys on it.

## Standalone bench result

[CLI excerpts](../../crates/drivers/zyxel-nwa/transcripts/v7.10-acge.4/dppsk.txt) show both security modes read back on an unreferenced profile. The DPPSK list started empty. An empty `default` profile appeared during testing and another profile creation failed with “over size”. That error was about profiles. Entry help offered indices 1–2048 and asked for a `keyhash`. Removal help offered `no all`. Neither the hash format nor a supported single-key update procedure was established. The index range is no guarantee of usable key capacity.

No entry was submitted. No SSID or radio was changed. The temporary profiles were removed and a fresh session confirmed the original empty list. No settings were saved and the firmware stayed unchanged.

## What the router could learn

| Question | Evidence and limits |
| --- | --- |
| Can clients share one Wi-Fi name with distinct keys? | The [guide's Personal setup](https://download.zyxel.com/NWA50AX_PRO/user_guide/NWA50AX%20PRO_V7.10_Ed1.pdf#page=146) describes a shared key. There is no verified capacity for independent keys, no evidence of adding or revoking one while other clients stay connected, and no demonstrated phone, laptop or TV behaviour with DPPSK. |
| Does RADIUS identify the key? | The [existing trial](../../crates/drivers/zyxel-nwa/transcripts/v7.10-acge.4/psk-and-radius.txt) accepted server and MAC authentication commands under WPA2-PSK. It did not exercise `dppsk-radius`. No captured request establishes whether the AP sends a username, a key identifier or a secret. |
| Can a key select a group VLAN? | [Table 49](https://download.zyxel.com/NWA50AX_PRO/user_guide/NWA50AX%20PRO_V7.10_Ed1.pdf#page=144) assigns a VLAN to the SSID. The [trial summary](../../crates/drivers/zyxel-nwa/transcripts/README.md) records static bridging and a failed RADIUS VLAN trial. Neither establishes per-key VLAN assignment across APs. |
| Which key did a station use? | [Station Info, table 31](https://download.zyxel.com/NWA50AX_PRO/user_guide/NWA50AX%20PRO_V7.10_Ed1.pdf#page=100) lists station address, SSID and security mode but no key identifier. The [trial's](../../crates/drivers/zyxel-nwa/transcripts/v7.10-acge.4/psk-and-radius.txt) `show wireless-hal station info` returned no rows. A [populated WPA2 control](https://github.com/aquamoth/wrenway/blob/research/nwa50ax-pro-radius-and-reboot/docs/research/nwa50ax-pro-radius-and-reboot/radius.txt#L197-L214) shows address, SSID and security mode without a key ID. DPPSK output remains unknown. No reviewed source establishes a key identifier in local logs or syslog. |

## What would change the decision

For [Device](../../CONTEXT.md), require a successful association record pairing the station address with a stable, non-secret key identifier. A shared SSID, security mode or group VLAN cannot distinguish devices in the same group. Even if two keys work, automatic linking still needs that record.

A future isolated test on this build should first check whether the SSID is visible and two different keys work. If so, compare populated station output, logs and any RADIUS events while changing the address and then the key independently. Check VLAN tags and whether revoking one key interrupts the other station. Retain only sanitised evidence.

## OpenWrt comparison

The [earlier per-device key research](https://github.com/aquamoth/wrenway/blob/research/one-wifi-code-per-device-groups/docs/research/one-wifi-code-per-device-groups.md) describes the intended experience. A phone, laptop or TV joins one WPA2-Personal network with its own password. In hostapd, a wildcard entry in `wpa_psk_file` can carry `keyid` for identification and `vlanid` for placement. Wrenway would need to provision the same identifiers across APs and consume the station address and matched ID on connect. Verify that the OpenWrt configuration actually emits `keyid` since the documented station mapping generates the VLAN and key alone. A copied key would identify its holder as the same device.
