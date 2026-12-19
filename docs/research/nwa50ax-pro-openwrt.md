# OpenWrt on the NWA50AX PRO, and the way back to Zyxel's firmware

Research for [#254](https://github.com/aquamoth/wrenway/issues/254), part of the map [#239](https://github.com/aquamoth/wrenway/issues/239). This is reading only: the OpenWrt source tree and release downloads, the commits and pull requests that added the device and its siblings, the OpenWrt wiki and Table of Hardware, and Zyxel's firmware notes and guides. No unit or lab was contacted. Questions only the unit can answer are listed at the end, for [#255](https://github.com/aquamoth/wrenway/issues/255).

Marks: **[U]** unconfirmed, the sources don't settle it. **[I]** an inference from the sources, not a statement in them. **[S]** stated first-hand for a sibling with the same flash layout and boot handling, not for the NWA50AX PRO itself.

## Answer in short

- **Supported.** OpenWrt supports the NWA50AX PRO as `mediatek/filogic`, profile `zyxel_nwa50ax-pro`, since **23.05.0** [C-ADD] [TOH] [TAGS]. The current stable release, **25.12.6**, has a factory, a sysupgrade and an initramfs image for it [REL]. Wrenway's lab already runs 25.12.6.
- **Install from stock through Zyxel's web UI,** under Maintenance > File Manager > Firmware Package, with the OpenWrt `squashfs-factory.bin` renamed to a short name [C-ADD] [WIKI] [C-PTP]. **The catch is the dual-image layout:** OpenWrt runs only from slot 0 (A), and Zyxel writes an upload into the slot that isn't running. The stock firmware must therefore run from **slot 1 (B)** when OpenWrt is uploaded. If it runs from slot 0, flash any Zyxel firmware once more first, to swap slots [C-ADD] [WIKI] [ISS14566].
- **Neither V7.10(ACGE.4) nor V7.12(ACGE.1) is known to block it, but neither is confirmed for this model. [U]** The factory image only needs to carry the right model ID; it isn't signed [MKITS] [C-WAX300H]. Zyxel's release notes for V7.10 Patch 4, V7.12 Patch 0 and V7.12 Patch 1 say nothing about signing or refusing images [RN710P4] [RN712P0] [RN712P1]. In November 2026 the porter of a sibling with the same layout installed through the web UI from V7.11 and V7.12 [C-PTP] **[S]**. No first-hand report for the NWA50AX PRO at V7.10 or V7.12 was found.
- **The way back needs no serial console, if it goes as documented. [S]** OpenWrt never writes slot 1, which keeps the stock firmware that ran before the install [DTS]. From OpenWrt, `zyxel-bootconfig` marks slot 1 valid and active. After a reboot the stock firmware runs again [C-PTP] [C-WAX300H] **[S]**. Uploading a Zyxel firmware from there writes slot 0 over OpenWrt **[I]**. A factory reset then leaves the unit stock **[I]**. The NWA50AX PRO's own commit and wiki page don't describe this path; they describe only the serial path. Confidence: high that slot 1 boots, because the bootloader picks the slot from `bootconfig`, which is exactly what the tool writes. Medium that nothing else differs from stock, which is for #255.
- **The fallback is the serial console and the bootloader's TFTP.** The console is reachable without opening the case. From the bootloader, `atnz` flashes a Zyxel `.bin` into both slots [WIKI], or an OpenWrt initramfs boots from TFTP [C-ADD].
- **Brick risks:** uploading OpenWrt while slot 0 runs (one reported case needed the serial console [ISS14566]); writing the `mrd` partition (MAC address and serial number), which the wiki's "unlock U-Boot" section does and which is never needed here; and forcing a non-OpenWrt image through `sysupgrade`. OpenWrt itself never writes the bootloader, factory calibration, `mrd` or slot 1 [DTS]. **Have a 3.3 V USB serial adapter at hand,** even though the happy path doesn't need it.
- **Wrenway's OpenWrt driver fits with no new code [I].** It already accepts a single-port access point whose `br-lan` has only `eth0` [DRV]. The board's first boot is exactly that: `lan` on `eth0`, no WAN, radios off, 192.168.1.1 with a DHCP server [NET] [WIKI]. Two things matter. The release image has `wpad-basic-mbedtls`, so devices get their group subnet, not their group VLAN, unless the owner installs an image with full `wpad` [MAN] [DRV]. And the 2.5G PHY may drop its link at gigabit, an open issue whose workaround lives outside UCI [ISS14192] [WIKI].

## Support

| | |
|---|---|
| Target, subtarget, profile | `mediatek/filogic`, `zyxel_nwa50ax-pro`, board name `zyxel,nwa50ax-pro` [MK] [REL] |
| Added | commit `f0445746f6fd`, committed 2023-07-21 to the main branch, cherry-picked to `openwrt-23.05` on 2023-07-23 [C-ADD] |
| First release | **23.05.0**. The device is in `v23.05.0-rc3` and every tag after it, not in `rc2` [TAGS]. The ToH says the same [TOH] |
| Current stable | **25.12.6** (`r33311-981c978eff`), with `squashfs-factory.bin`, `squashfs-sysupgrade.bin` and `initramfs-kernel.bin` [REL]. Old stable 24.10.8 has the same three [REL] |
| Same image | The NWA90AX Pro is listed as the same device since 25.12 [MK] [C-NWA90] |
| Hardware | MT7981B, 512 MB DDR4, 256 MB SPI NAND, one 2.5G port on a MaxLinear GPY211 PHY, one reset button, one multi-colour LED [C-ADD] [TOH] |

What works, from the source:

- **Both radios.** The device tree enables the MT7981's Wi-Fi with both bands and their calibration and MAC addresses [DTS]. The image adds `kmod-mt7915e`, `kmod-mt7981-firmware` and `mt7981-wo-firmware` [MK]. The ToH gives 2.4 GHz 2×2 and 5 GHz 2×3:2, mt76 driver [TOH]. Both radios are off at first boot [WIKI].
- **Ethernet.** `eth0` on the GPY211 at up to 2.5G [DTS], on the LAN bridge [NET]. Failsafe mode uses it since 2024 [C-FAILSAFE]. **Known issue:** the link drops and returns every few minutes at 1 Gbit/s with some link partners. The issue is open since 2023 [ISS14192]. The wiki's workaround advertises only 100 and 1000 Mbit/s with `ethtool -s eth0 advertise 0x028`, from `/etc/rc.local` or a hotplug script [WIKI].
- **PoE.** The unit takes 802.3at PoE+ or 12 V [TOH]. Power input needs no software, and the source has nothing for it **[I]**. Whether either firmware lowers radio power on 802.3af isn't documented for this model **[U]**.
- **LEDs.** The status LED's green, blue and red parts are GPIO LEDs: green for boot and running, red for failsafe and upgrade [DTS]. The PHY's amber and green LEDs show the uplink's speed and activity [LEDS].
- **The second firmware slot** is left alone, read-only. OpenWrt lives only in slot 0 (`ubi`), and on every boot it marks slot 0 valid and active in `bootconfig` [DTS] [BOOTCFG]. OpenWrt has no A/B fallback of its own **[I]**.
- **Reset button** as `reset` [DTS], so OpenWrt's usual factory reset by button works **[I]**.
- Not relevant here, but open: 802.11s mesh can freeze the unit [ISS16477].

## The flash layout

From the device tree, identical in 25.12.6 and on the main branch [DTS]. Read-only means the kernel won't write it.

| Partition | Offset | Size | OpenWrt | What it is |
|---|---|---|---|---|
| `BL2` | 0x0 | 1 MB | read-only | first bootloader stage |
| `u-boot-env` | 0x100000 | 512 KB | writable, but no `fw_env` config for this board [ENV] | bootloader environment |
| `Factory` | 0x180000 | 2 MB | read-only | Wi-Fi calibration |
| `FIP` | 0x380000 | 2 MB | read-only | U-Boot |
| `ubi` | 0x580000 | 50 MB | **writable** | slot 0: OpenWrt, or a Zyxel firmware |
| `ubi_1` | 0x3780000 | 50 MB | read-only | slot 1: a Zyxel firmware |
| `rootfs-data` | 0x6980000 | 60 MB | read-only | Zyxel's data **[I]** |
| `logs` | 0xa580000 | 58.5 MB | read-only | Zyxel's logs |
| `myzyxel` | 0xe000000 | 15 MB | read-only | Zyxel's own use **[U]** |
| `bootconfig` | 0xef00000 | 512 KB | **writable** | which slot boots, and each slot's status |
| `mrd` | 0xef80000 | 512 KB | read-only | manufacturer data: MAC address, serial number, model |

- `bootconfig` holds two bytes that matter: each slot's status (`none`, `new`, `valid` or `invalid`) and the active slot (0 or 1). `zyxel-bootconfig <mtd> get-status | set-image-status <0|1> <status> | set-active-image <0|1>` reads and writes them [BOOTCFG].
- Counted from 0 in this order, `bootconfig` is `/dev/mtd9` and `mrd` is `/dev/mtd10` **[I]**. The wiki's dump of `/dev/mtd10` on OpenWrt shows the MRD [WIKI]. Read the number from `/proc/mtd` on the unit rather than trusting it.
- The image recipe caps OpenWrt at the slot's 51200 KB and puts the kernel inside UBI [MK]. NMBM bad-block remapping covers that UBI area because U-Boot loads the kernel from it [C-NMBM].

## Installing from stock

### The factory image

`IMAGE/factory.bin := append-ubi | check-size | zyxel-fit-filogic` [MK]. The script wraps OpenWrt's UBI image in a FIT, with a `compat-models` list (`80 e1 81 e1`, padded with `ff ff`), `fw_version = "9.99(###.1)"` and a SHA-256 hash [MKITS]. Nothing is signed. "The stock firmware checks [the model ID] before accepting it" [C-WAX300H] **[S]**. A November 2026 rework says "The NWA50AX Pro factory image is unchanged" [C-COMMON] [C-IDS].

### Slot A only

From the commit that added the device [C-ADD]:

> As the device uses a dual-image partition layout, OpenWrt can only installed on Slot A. This requires the current active image prior flashing the device to be on Slot B.
>
> In case this is not the case, OpenWrt will boot only one time, returning to the ZyXEL firmware the second boot.
>
> If this happens, first install a ZyXEL firmware upgrade of any version and install OpenWrt after that.

The wiki puts it in terms of upgrades. A unit never upgraded can take OpenWrt at once. After an odd number of upgrades the install fails, because "the OEM firmware uses two different 'slots'" [WIKI]. So a new unit runs from slot 1 (B), and each upgrade swaps slots **[I]**. For the lab unit, how often it was upgraded is unknown, so check (below).

**Not always a clean fallback.** In [ISS14566], a new unit upgraded once and then given OpenWrt 23.05.2 didn't boot, didn't answer on the network, and was recovered over the serial console. The reporter guessed it ran "OpenWrt kernel with Zyxel rootfs". A maintainer asked whether a second reboot would have brought Zyxel's firmware back; the issue was closed unanswered. The maintainer also explained that OpenWrt can't refuse the wrong slot, because Zyxel's code does the writing. **[U]** whether a wrong-slot install always comes back on its own.

### How to tell which slot runs

- **Zyxel's web UI** [WIKI]: Maintenance > Diagnostics > Diagnostics > Collect Now > Download. In the `.tar.bz2`, `debug/diag_zysh_system/diag_zysh_system.dbg` has a line `Current Image num`. Install OpenWrt only when it is **1**. Otherwise upload a Zyxel firmware (the same version is fine) and check again.
- **Zyxel's CLI [S][U]:** for the WAX300H, `debug dual-image show` shows the slots and `debug dual-image set boot-image image1` switches to slot 1, "via serial/SSH/telnet" [C-WAX300H]. Zyxel's CLI guide says `debug` commands are "For support personnel only! The device needs to have the debug flag enabled" [CLI Table 4]. Whether the NWA50AX PRO accepts them at V7.12 is for #255. If it does, it is a quicker check over SSH than the diagnostics dump.

### Which Zyxel versions allow it

- **Documented to accept the factory image:** 6.65(ACGE.1) on this model, which wrote it into the wrong slot in [ISS14566], so the upload itself was accepted. On the sibling NWA55AX PTP, "flash from 7.11 to 7.12, or from 7.11 to 7.10. Afterwards another upload of OpenWrt factory.bin will succeed" [C-PTP] **[S]**.
- **V7.10(ACGE.4)** and **V7.12(ACGE.1)** on the NWA50AX PRO: **[U]**. Nothing found says they refuse it, and their release notes mention no image signing [RN710P4] [RN712P0] [RN712P1].
- **Quirks of the upload page:** a long filename fails with `errno: -25000 errmsg: Warning ULCGI unalbe to parse CGI query!`, so rename the file to something short such as `factory.bin` [WIKI] [C-PTP]. "In later OEM firmware versions, you may have to set a new password before being able to proceed" [WIKI]. Zyxel's guide: an upload takes up to five minutes, and the unit must not be switched off meanwhile [UG §18.3].
- The latest Zyxel firmware on 2026-12-19 is **V7.12(ACGE.1)C0** (release note dated October 19, 2026) [ZY-DL] [RN712P1].

### Other routes

- **TFTP from the serial console** [C-ADD]: interrupt U-Boot, then `atnf <initramfs file>`, `atna <unit's address>`, and `atns "<server address>; tftpboot; setenv fdt_high 0xffffffffffffffff; bootm"`. The `atns` command is "abused" to run more commands than the locked-down U-Boot allows. In the booted initramfs, set slot 0 valid and active with `zyxel-bootconfig`, copy the sysupgrade image over, and run `sysupgrade -n`.
- The wiki notes that a TFTP transfer may need the computer's port forced to 100 Mbit/s [WIKI].

## The way back to stock

### From OpenWrt, without a serial console [S]

For the NWA55AX PTP and Pro, whose porter states they share the NWA50AX PRO's device tree [C-DEDUP], the porter writes under "Restoring factory firmware" [C-PTP]:

> OpenWrt installs into the first A/B slot, while vendor firmware remains in the second slot. You can activate the second slot (1) from within OpenWrt:
>
>     zyxel-bootconfig /dev/mtd9 get-status
>     zyxel-bootconfig /dev/mtd9 set-image-status 1 valid
>     zyxel-bootconfig /dev/mtd9 set-active-image 1
>     reboot

The WAX300H commit, which "shares the flash layout, bootloader, dual-image handling and image recipe of the NWA50AX Pro", gives "OpenWrt to stock: `zyxel-bootconfig /dev/mtd9 set-active-image 1`" [C-WAX300H].

Why this should hold on the NWA50AX PRO **[I]**: the same tool and hook are installed for it [BOOTCFG], its slot 1 is read-only under OpenWrt [DTS], and the commit that added it already relies on the bootloader booting whichever slot `bootconfig` names [C-ADD]. OpenWrt's preinit sets slot 0 active again on every boot [BOOTCFG]. After the switch, nothing of OpenWrt runs to undo it.

**Which version comes back:** whatever Zyxel firmware was running when OpenWrt was uploaded. That is V7.12(ACGE.1) if the steps below are followed. To restore a different version, upload it afterwards from the stock web UI.

### Making both slots stock again [I]

After booting slot 1, slot 0 still holds OpenWrt. Uploading a Zyxel firmware through the web UI writes the slot that isn't running, so slot 0 gets the Zyxel firmware, and the unit switches to it [C-ADD] [WIKI]. Both slots then hold Zyxel firmware. Then do a factory reset: Zyxel's settings live outside the slots, untouched by OpenWrt [DTS], so the unit would otherwise come back with the settings it had before OpenWrt **[I]**.

### From the bootloader, with a serial console

- The wiki shows a full serial session for this model: `atna <unit's address>`, `atns <server address>`, `atnz 665ACGE1C0.bin` (a Zyxel firmware `.bin`). U-Boot checks the FIT's hashes, then runs its script, which flashes `ubi` and `ubi_1` and skips the bootloader, `bootconfig`, `mrd` and the other partitions. Then `atsr` reboots [WIKI].
- The WAX300H's commit gives the same: TFTP server, stock image renamed `ZLD-current`, interrupt the boot, `atnz`, then `atgo` [C-WAX300H] **[S]**.
- The wiki's session used 6.65(ACGE.1). Whether a V7.12 `.bin` has the same script **[U]**.
- Zyxel's own guide describes a recovery by FTP to 192.168.1.1 and `atuk` or `atur` over XMODEM [CLI §23.9–23.10]. That guide covers several Zyxel families, and this model's U-Boot lists no `atuk` or `atur` [WIKI], so it doesn't apply here **[I]**.

### Is a restored unit truly stock?

- **Untouched by OpenWrt** [DTS]: the bootloader (`BL2`, `FIP`), Wi-Fi calibration, `mrd`, slot 1, `rootfs-data`, `logs` and `myzyxel` are all read-only. OpenWrt has no configuration for `u-boot-env` on this board [ENV]. OpenWrt writes only slot 0 and `bootconfig`.
- **The label password and Nebula:** the label password comes from the unit itself (`username admin use-unique-default-password` [CLI §4.6]). The serial number and MAC address are in `mrd` [WIKI]. With `mrd` untouched, the label password and the identity Nebula knows should survive **[I]**. Not confirmed **[U]** for #255.
- **`bootconfig`** ends as the last Zyxel upgrade left it **[I]**.
- **The firmware check:** the web UI's Check now compares against Zyxel's server [UG §18.3]. Nothing suggests OpenWrt affects it **[I]**.
- **Never "unlock" U-Boot.** The wiki's "Unlock Stock U-Boot" section writes a debug flag into `mrd` through the `mtd-rw` module, loaded with `i_want_a_brick=1` [WIKI]. A restored unit with that flag isn't stock, and a bad write to `mrd` could lose its MAC address and serial number **[I]**. Nothing here needs it.

## Risks

| Risk | What happens | Avoided by |
|---|---|---|
| OpenWrt uploaded while slot 0 runs | It goes into slot 1. Documented: one OpenWrt boot, then back to Zyxel [C-ADD]. Reported: no boot until serial recovery [ISS14566] | Check `Current Image num` is 1 first [WIKI] |
| Power lost during an upload | Not documented for this model **[U]**. Slot 1 keeps the firmware that ran, so the bootloader can still boot it by `bootconfig` **[I]** | A steady power supply for the five minutes [UG §18.3] |
| Writing `mrd` | Loss of MAC address, serial number, model data **[I]** | Never load `mtd-rw` or run the "unlock" steps |
| Forcing a Zyxel `.bin` through `sysupgrade -F` | Not a supported path; OpenWrt's sysupgrade expects its own tar image [MK] **[U]** what it would do | Use `zyxel-bootconfig`, or the bootloader |
| An image for another model | The NWA50AX (not PRO) is another target, `ramips` [PR23183]. The stock firmware checks the model ID [C-WAX300H] **[S]**, and `sysupgrade` checks the board name **[I]** | Download the `zyxel_nwa50ax-pro` profile only |
| Link flapping at gigabit | The AP keeps dropping off the network [ISS14192] | The `ethtool` workaround [WIKI], or a link partner that doesn't trigger it |

**The serial console.** It isn't needed for install or the way back if the slot is right **[S]**. It is the only recovery if a boot fails. It is "below the rubber cover next to the ethernet port", 3.3 V logic, 115200 8N1 [C-ADD] [WIKI]. Pin 1, marked "▲" on the case, is a 3.3 V output to leave unconnected. Pin 2 is the AP's transmit, pin 3 its receive, pin 4 ground [WIKI]. U-Boot's prompt to stop autoboot is `<Esc><Esc>` within 2 seconds [WIKI]. **Have a 3.3 V USB-UART adapter and a TFTP server ready before starting.**

## Whether Wrenway's OpenWrt driver fits

The driver adopts "a router build with disabled factory radios adopted as an access point", over UCI and ubus, through HTTPS as LuCI does [DRV].

- **Single port: already handled.** A `br-lan` whose only port is `eth0` is accepted as an access point, and port 1 maps to `eth0` [DRV]. The board's first boot is `ucidef_set_interface_lan "eth0"` [NET], so `lan` on `br-lan` over `eth0` **[I]**, with no WAN, at 192.168.1.1 with a DHCP server and the radios off [WIKI]. The driver's factory address is 192.168.1.1 [DRV]. Retiring the router roles copes with a missing `wan` [DRV].
- **Release and model.** The driver confirms firmware 25.12.6 under the model name "OpenWrt access point", whatever the board [DRV]. 25.12.6 is the current release for this unit [REL]. So it would be offered as the confirmed model **[I]**. Whether the core should say which board it is, is a product question for the map, not a driver gap.
- **HTTPS and ubus:** the release image has `luci`, `luci-ssl`, `uhttpd`, `uhttpd-mod-ubus` and `rpcd` [MAN] **[I]**: the manifest is the target's, not this profile's.
- **Group VLANs:** the release image has `wpad-basic-mbedtls` [REL] [MAN]. The driver reads `hostapd` features from `luci getFeatures`: no EAP means no RADIUS, so devices get their group subnet, as on the stock Zyxel firmware [DRV]. Group VLANs need an image built with full `wpad`, from the Firmware Selector or the ImageBuilder **[I]**. The lab's simulated APs use 25.12.6 with full `wpad` [LAB].
- **Fast handover:** the driver sets `ieee80211r` when `hostapd` reports `11r` [DRV]. Whether `wpad-basic-mbedtls` reports it on this unit **[U]**.
- **Two radios:** the driver configures every `mac80211` radio [DRV]. Both are `mac80211` here [DTS] [MK] **[I]**.
- **Possibly new:** if the link flaps [ISS14192], the workaround is a boot script, not UCI [WIKI]. The driver writes only UCI's `network` and `wireless` and never service files [DRV]. That would be a hand step, or a driver change, only if #255 shows the flapping on the lab's switch.
- **Nothing in the dual-image layout concerns the driver:** OpenWrt's preinit keeps slot 0 active on every boot [BOOTCFG]. A factory reset in OpenWrt (`firstboot`, or the reset button) returns it to its first boot, ready to adopt again **[I]**.

## Procedure

For the bench unit, after its adoption at V7.10(ACGE.4) (#255). Addresses are examples from `192.0.2.0/24`.

### Before starting

1. Download from Zyxel: `NWA50AX PRO_7.12(ACGE.1)C0.zip`. Unzip it to get its `.bin` [ZY-DL] [UG §18.3].
2. Download from OpenWrt 25.12.6, `mediatek/filogic`: `openwrt-25.12.6-mediatek-filogic-zyxel_nwa50ax-pro-squashfs-factory.bin`, `…-squashfs-sysupgrade.bin` and `…-initramfs-kernel.bin`. Check them against their SHA-256 in `profiles.json` or `sha256sums` [REL]. Copy the factory image to `factory.bin`.
3. Have at hand: a 3.3 V USB-UART adapter with jumper leads, a TFTP server on a computer cabled to the unit, and both the Zyxel `.bin` and the initramfs image in its root.
4. Save the unit's Zyxel configuration (Maintenance > File Manager > Configuration File) [UG §18.2].

### 1. Zyxel V7.10 to V7.12

1. In the web UI: Maintenance > File Manager > Firmware Package, upload the V7.12(ACGE.1) `.bin`. Wait at least five minutes [UG §18.3].
2. Sign in. The dashboard should show V7.12(ACGE.1). Check adoption here, as the map asks.

### 2. Make sure slot 1 runs

1. Maintenance > Diagnostics > Diagnostics > Collect Now > Download. In the archive, read `Current Image num` in `debug/diag_zysh_system/diag_zysh_system.dbg` [WIKI]. If the CLI accepts it, `debug dual-image show` over SSH may say the same **[S][U]**.
2. If it is **0**, upload the same V7.12(ACGE.1) `.bin` again, wait, and check again. It must read **1**.
3. Now both slots should hold Zyxel firmware: slot 1 runs V7.12, and slot 0 holds whatever ran before **[I]**.

### 3. Install OpenWrt

1. Maintenance > File Manager > Firmware Package, upload `factory.bin` [WIKI] [C-PTP].
2. After a few minutes the LED stays green [WIKI]. The unit is at 192.168.1.1 and serves DHCP on its port [WIKI]. Connect it to an isolated segment, not to the household LAN, as for any factory OpenWrt router.
3. Sign in as `root` with no password, over SSH or LuCI. Check:
   - `ubus call system board` shows `zyxel,nwa50ax-pro` and 25.12.6;
   - `cat /proc/mtd`: find `bootconfig`'s number, expected `mtd9`;
   - `zyxel-bootconfig /dev/mtd9 get-status`: active image 0, image 0 valid. Note image 1's status.
4. Adopt it with Wrenway, as the map asks.

**If it boots back into Zyxel's firmware instead,** slot 0 was running. Go back to step 2. **If it boots into nothing,** go to the serial recovery below.

### 4. Back to Zyxel's firmware

1. From OpenWrt, with `bootconfig`'s number from `/proc/mtd` [C-PTP] **[S]**:
   ```
   zyxel-bootconfig /dev/mtd9 get-status
   zyxel-bootconfig /dev/mtd9 set-image-status 1 valid
   zyxel-bootconfig /dev/mtd9 set-active-image 1
   zyxel-bootconfig /dev/mtd9 get-status
   reboot
   ```
2. The unit should boot Zyxel V7.12(ACGE.1) from slot 1, with its settings from before step 3 **[I]**. Find it by DHCP, as before.
3. Web UI: Maintenance > File Manager > Firmware Package, upload the V7.12(ACGE.1) `.bin`. This overwrites OpenWrt in slot 0 and switches to it **[I]**.
4. Factory reset: hold the reset button about ten seconds, until the power LED blinks [UG §26.6].
5. Check that the unit is stock: the first sign-in takes the **label password**; the dashboard shows V7.12(ACGE.1); the CLI's `show version`, `show serial-number` and `show mac` agree with the label; `show nebula claim status`; the diagnostics file's `Current Image num`; Check now finds no newer firmware. Check adoption, as the map asks.

### Serial recovery, if a boot fails

1. Power off. Remove the rubber cover next to the Ethernet port. Connect adapter ground to pin 4, adapter RX to pin 2 (the AP's TX), adapter TX to pin 3 (the AP's RX). Leave pin 1 unconnected [WIKI]. 115200 8N1.
2. Power on and press `Esc` `Esc` at "Autoboot in 2 seconds" [WIKI].
3. **Back to stock** [WIKI]: with the Zyxel `.bin` on the TFTP server,
   ```
   atna 192.0.2.88
   atns 192.0.2.66
   atnz <the Zyxel .bin's name>
   atsr
   ```
   It should flash both `ubi` and `ubi_1`. Then continue with step 4.4.
4. **Or OpenWrt again** [C-ADD]: with the initramfs image on the TFTP server,
   ```
   atnf openwrt-25.12.6-mediatek-filogic-zyxel_nwa50ax-pro-initramfs-kernel.bin
   atna 192.0.2.88
   atns "192.0.2.66; tftpboot; setenv fdt_high 0xffffffffffffffff; bootm"
   ```
   then in OpenWrt `zyxel-bootconfig /dev/mtd9 set-image-status 0 valid`, `zyxel-bootconfig /dev/mtd9 set-active-image 0`, copy the sysupgrade image over, and `sysupgrade -n <file>`.
5. If the transfer keeps failing, force the computer's port to 100 Mbit/s, for example `ethtool -s <port> advertise 0x008` [WIKI].

## Questions only the unit can answer

For [#255](https://github.com/aquamoth/wrenway/issues/255).

1. Which slot runs now, at V7.10(ACGE.4), and after the upgrade to V7.12(ACGE.1)? Does `Current Image num` swap with each upgrade?
2. Does V7.12's CLI accept `debug dual-image show` and `debug dual-image set boot-image image1` over SSH, with the debug flag off? Do they agree with the diagnostics file?
3. Does V7.12(ACGE.1) accept the 25.12.6 `factory.bin`, and is the short filename still needed?
4. Is the first boot as the driver expects: `br-lan` with only `eth0`, `lan` static at 192.168.1.1, no `wan`, both radios `mac80211` and disabled? Does the driver recognise and adopt it?
5. Is `bootconfig` `/dev/mtd9`? What does `get-status` say right after install: is image 1 still `valid`?
6. Does `luci getFeatures` report `11r` with `wpad-basic-mbedtls`? Does fast handover work between two units?
7. Does the link flap on the lab's switch at 1G or 2.5G? Does `ethtool -s eth0 advertise 0x028` stop it?
8. After `set-active-image 1` and a reboot, does V7.12 boot with its old settings? Does a Zyxel upload from there overwrite slot 0 and switch to it?
9. After the factory reset, does the label password work, are the MAC address, serial number and Nebula claim status as before, and does the diagnostics file show the expected slot?
10. Do both radios reach full power on PoE, under each firmware?
11. If the serial console is used: does the V7.12 `.bin` flash both slots through `atnz` as the 6.65 image did?

## Sources

OpenWrt source, read on 2026-12-19 at `main` `090705cb94d1` and at tag `v25.12.6` (`22dd0e28678a`):

- [C-ADD] "mediatek: add support for ZyXEL NWA50AX Pro", commit `f0445746f6fd96fc7c5394b238153bd2ff22bc5b`, committed 2023-07-21 by the porter. <https://github.com/openwrt/openwrt/commit/f0445746f6fd96fc7c5394b238153bd2ff22bc5b> (on 23.05: `476bf135fcec`, 2023-07-23)
- [C-NMBM] "mediatek: enable NMBM remapping for NWA50AX Pro UBI", `6dc0675e5b9d`, 2023-08-25. <https://github.com/openwrt/openwrt/commit/6dc0675e5b9d59a882972b8d478ee9fa8496ae51>
- [C-FAILSAFE] "mediatek: fix failsafe ethernet for NWA50AX Pro", `b589434a0b38`, 2024-02-11. <https://github.com/openwrt/openwrt/commit/b589434a0b38435bd1ce3a9be3af75ed188e88e0>
- [C-NWA90] "mediatek: add support for Zyxel NWA90AX PRO", `e34e874a11f0`, 2025-07-12. <https://github.com/openwrt/openwrt/commit/e34e874a11f0506ff17365819bc101a455dc503e>
- [C-WAX300H] "mediatek: add support for Zyxel WAX300H", `dc63bfff7a00`, 2026-11-19, PR #25506. <https://github.com/openwrt/openwrt/commit/dc63bfff7a00e870b480c30c2dd7836567551601>, <https://github.com/openwrt/openwrt/pull/25506>
- [C-COMMON] "mediatek: filogic: add common image recipe for Zyxel MT7981B devices", `6bce3800fb0b`, 2026-11-19. <https://github.com/openwrt/openwrt/commit/6bce3800fb0ba677fde3cfe0947806c0911f850d>
- [C-IDS] "scripts: mkits-zyxel-fit-filogic: take a list of model IDs", `94b5aa2d6379`, 2026-11-19. <https://github.com/openwrt/openwrt/commit/94b5aa2d63799e47b8da4dbc75d92a6ffd5d271f>
- [C-PTP] "mediatek: add support for Zyxel NWA55AX PTP", `8fa5009d5601`, 2026-11-20, by its porter; the same text in PR #25510. <https://github.com/openwrt/openwrt/commit/8fa5009d5601509c96074c31895acd9f856ebcef>, <https://github.com/openwrt/openwrt/pull/25510>
- [C-DEDUP] "mediatek: deduplicate device trees of Zyxel mt7981b models", `5edb058ae6ea`, 2026-11-27 ("Tested on all models except WAX300H"). <https://github.com/openwrt/openwrt/commit/5edb058ae6ea66462defe2c4327bf737fc646906>
- [DTS] `target/linux/mediatek/dts/mt7981b-zyxel-nwa50ax-pro.dts` at `v25.12.6`, and with `mt7981b-zyxel-common.dtsi` at `main`. <https://github.com/openwrt/openwrt/blob/v25.12.6/target/linux/mediatek/dts/mt7981b-zyxel-nwa50ax-pro.dts>, <https://github.com/openwrt/openwrt/blob/main/target/linux/mediatek/dts/mt7981b-zyxel-common.dtsi>
- [MK] `target/linux/mediatek/image/filogic.mk`, `Device/zyxel_nwa50ax-pro` at `openwrt-23.05`, `openwrt-24.10`, `openwrt-25.12` and `main` (`Device/zyxel_filogic_common`). <https://github.com/openwrt/openwrt/blob/main/target/linux/mediatek/image/filogic.mk>
- [MKITS] `scripts/mkits-zyxel-fit-filogic.sh` at `main`. <https://github.com/openwrt/openwrt/blob/main/scripts/mkits-zyxel-fit-filogic.sh>
- [BOOTCFG] `package/utils/zyxel-bootconfig` (`files/95_apply_bootconfig`, `src/zyxel-bootconfig.c`) at `v25.12.6` and `main`. <https://github.com/openwrt/openwrt/tree/main/package/utils/zyxel-bootconfig>
- [NET] `target/linux/mediatek/filogic/base-files/etc/board.d/02_network`. [LEDS] `…/01_leds`. <https://github.com/openwrt/openwrt/tree/main/target/linux/mediatek/filogic/base-files/etc/board.d>
- [ENV] `package/boot/uboot-tools/uboot-envtools/files/mediatek_filogic` at `openwrt-25.12`, no entry for this board. <https://github.com/openwrt/openwrt/blob/openwrt-25.12/package/boot/uboot-tools/uboot-envtools/files/mediatek_filogic>
- [TAGS] `filogic.mk` at tags `v23.05.0-rc2` (absent), `v23.05.0-rc3`, `v23.05.0-rc4` and `v23.05.0` (present). <https://github.com/openwrt/openwrt/tags>

OpenWrt releases, read on 2026-12-19:

- [REL] `.versions.json` (stable 25.12.6, old stable 24.10.8) and `profiles.json` of 25.12.6 and 24.10.8, `mediatek/filogic`, profile `zyxel_nwa50ax-pro`. <https://downloads.openwrt.org/.versions.json>, <https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/profiles.json>
- [MAN] `openwrt-25.12.6-mediatek-filogic.manifest`, the target's package list. <https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/openwrt-25.12.6-mediatek-filogic.manifest>

OpenWrt wiki and issues. The wiki refuses automated reads, so it was read through the Internet Archive:

- [WIKI] OpenWrt wiki, "ZyXEL NWA50AX Pro", last modified 2026/05/12, archived 2026-08-13. Community-written, "under construction". <https://openwrt.org/toh/zyxel/nwa50ax_pro>, snapshot <https://web.archive.org/web/20260813104739/https://openwrt.org/toh/zyxel/nwa50ax_pro>
- [TOH] OpenWrt Table of Hardware, "Techdata: ZyXEL NWA50AX Pro", archived 2026-08-26 (it still listed 24.10.5 as current). <https://openwrt.org/toh/hwdata/zyxel/zyxel_nwa50ax_pro>, snapshot <https://web.archive.org/web/20260826011749/https://openwrt.org/toh/hwdata/zyxel/zyxel_nwa50ax_pro>
- [ISS14566] "filogic: factory image bricks NWA50AX-PRO when installed to OEM firmware slot 0", opened 2024-02-06, closed 2024-02-25, with a maintainer's reply. <https://github.com/openwrt/openwrt/issues/14566>
- [ISS14192] "mediatek: Gigabit Link instabilities with MaxLinear GPY211 (ZyXEL NWA50AX Pro / ASUS TUF-AX4200)", open since 2023-12-10. <https://github.com/openwrt/openwrt/issues/14192>
- [PR23183] "ramips: enable U-Boot env access for Zyxel NWA50AX/NWA55AXE", closed 2026-05-01, shows the non-PRO model on `ramips`. <https://github.com/openwrt/openwrt/pull/23183>
- [ISS16477] "Kernel trace messages and eventual freeze when enabling 802.11s mesh on ZyXEL NWA50AX Pro", open since 2024-09-24. <https://github.com/openwrt/openwrt/issues/16477>
- No first-hand forum thread by the porter was found. The forum's search didn't answer automated reads.

Zyxel, read on 2026-12-19:

- [ZY-DL] Zyxel download library, NWA50AX PRO: firmware 7.10(ACGE.4)C0, 7.12(ACGE.0)C0 and 7.12(ACGE.1)C0. <https://www.zyxel.com/global/en/support/download?model=nwa50ax-pro>
- [RN712P1] *Access Points V7.12(P1)C0 Release Note*, October 19, 2026. <https://download.zyxel.com/NWA50AX_PRO/firmware/NWA50AX%20PRO_7.12(ACGE.1)C0_2.pdf>
- [RN712P0] *Access Points V7.12(P0)C0 Release Note*, July 27, 2026. <https://download.zyxel.com/NWA50AX_PRO/firmware/NWA50AX%20PRO_7.12(ACGE.0)C0_2.pdf>
- [RN710P4] *Access Points V7.10(P4)C0 Release Note*, January 19, 2026. <https://download.zyxel.com/NWA50AX_PRO/firmware/NWA50AX%20PRO_7.10(ACGE.4)C0_2.pdf>
- [UG] *NWA30/50/55/90 Series User's Guide*, Version 7.12–7.40 Edition 1, 7/2026: §18.2 Configuration File, §18.3 Firmware Package, §26.6 reset. <https://download.zyxel.com/NWA50AX_PRO/user_guide/NWA50AX%20PRO-UG.pdf>
- [CLI] *CLI Reference Guide NWA/IAP/WAX/WBE Series*, Version 7.12–7.40 Ed. 1, 8/2026: Table 4 (the `debug` row), §4.6, §23.7–23.10. <https://download.zyxel.com/NWA50AX_PRO/cli_reference_guide/NWA50AX%20PRO_V7.12.pdf>

Wrenway, at `origin/development` `1a57ffcc`:

- [DRV] `crates/drivers/openwrt/src/lib.rs` (`FACTORY_ADDRESS`, `CONFIRMED_FIRMWARE`, `MODEL_AP`, `first_boot`, `Bridge::port`) and `wifi.rs` (`retire_router`, `reconcile`). [../../crates/drivers/openwrt/src/lib.rs](../../crates/drivers/openwrt/src/lib.rs), [../../crates/drivers/openwrt/src/wifi.rs](../../crates/drivers/openwrt/src/wifi.rs)
- [LAB] [`docs/development/lab.md`](../development/lab.md), the Wi-Fi lab's APs.
- Earlier findings on this unit: [research/nwa50ax-pro-firmware](https://github.com/aquamoth/wrenway/blob/research/nwa50ax-pro-firmware/docs/research/nwa50ax-pro-firmware.md) and [research/nwa50ax-pro-capture](https://github.com/aquamoth/wrenway/blob/research/nwa50ax-pro-capture/docs/research/nwa50ax-pro-capture.md).
