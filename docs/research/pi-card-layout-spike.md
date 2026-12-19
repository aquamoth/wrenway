# Spike: one card for the 3B+ and the Pi 5, and the partition table the 3B+ accepts

Findings so far for [#264](https://github.com/aquamoth/wrenway/issues/264), part of the map [#261](https://github.com/aquamoth/wrenway/issues/261). The ticket ends with a card swapped between two boards. This page is everything before that: the cards, what is on them and why, and what emulation showed. **No board has been tried yet**, so the ticket's own question is still open; what waits for the boards is listed under "What the boards are to answer".

Everything here was run on the dev host on 2026-12-19: QEMU 8.2.2, rootless, the mkosi v26 that `cargo xtask image` fetches. The spike's files are beside this page, in [`pi-card-layout-spike/`](pi-card-layout-spike/); they are throwaway, and what they build goes to `target/pi-card-spike/`. The system on the cards is the one of the spike before ([#263](https://github.com/aquamoth/wrenway/issues/263)): Debian 13 arm64 on `linux-image-rpi-v8` 6.18.65, with an EROFS `/usr` checked by dm-verity.

Marks: **[D]** from Raspberry Pi's documentation, read on 2026-12-19 (the sources are at the end). **[I]** an inference, not something that was run. **[N]** not run. **[B]** waits for the boards.

## Answer so far

- **One boot partition can serve both boards [D], and the cards carry one.** It holds 14 files: three the 3B+ alone needs (its firmware), four device trees, three overlay files for the Pi 5's display, `config.txt`, `cmdline.txt`, the kernel and the initrd. The Pi 5 has its firmware in its EEPROM and ignores the 3B+'s.
- **Which table the 3B+ boots from is not known [B].** The documentation says the 3B+'s boot ROM "now supports GUID partitioning", in a note on booting from USB drives; it says nothing of the two stages after the ROM, and it says an SD card's table is an MBR. The Pi 5's bootloader reads a GPT and a hybrid MBR [D].
- **Three cards answer it,** the same partitions and files under three tables: a GPT, the same GPT with a hybrid MBR, and an MBR alone as the control.
- **Linux and systemd take the first two alike,** under emulation: both are a GPT to the kernel, `usrhash=` finds `/usr` on both, and **`systemd-repart` adds a partition to the hybrid card and leaves its MBR as it was**. The MBR card boots only with `/usr`'s two partitions named on the command line, and has no `systemd-repart`.
- **All three boot on QEMU's `raspi3b`** from the files on their own boot partition, with `/usr` on verity, and show the summary on the screen and on port 80.
- **The idle system uses about 70 MiB** (69 to 73) of 916 MiB on `raspi3b`. That is the spike's small system, not the appliance.

## What the boot partition holds

One FAT32 partition of 256 MiB, the card's first. `mkosi.finalize` sets the packages' files aside, and `make-cards` adds the rest. Only what the two boards load is on it, so a card that boots shows the list is enough.

| File | Who loads it | Why |
|---|---|---|
| `bootcode.bin` | the 3B+'s boot ROM | The ROM looks on the card for this one file and runs it; it loads `start.elf`. The Pi 5 doesn't use it: its bootloader is in the EEPROM [D] |
| `start.elf`, `fixup.dat` | the 3B+ (`bootcode.bin`) | The firmware that reads `config.txt`, picks the device tree and starts the kernel, and its matched linker file. The Pi 5 ignores both: its firmware is in the EEPROM [D] |
| `config.txt` | both | The Pi 5 needs one that isn't empty [D] |
| `cmdline.txt` | both | The kernel's command line, one line [D] |
| `kernel8.img` | both | The 64-bit kernel's name for the 3B+ and the Pi 5 alike. The Pi 5 looks for `kernel_2712.img` first and takes this one when that isn't there; the 3B+ starts 32-bit unless told otherwise [D]. `config.txt` names it for both. It is the package's `vmlinuz`, a gzip archive, which the firmware takes [D] |
| `initramfs8` | both | mkosi's initrd. `config.txt` names it (`initramfs initramfs8 followkernel`) [D] |
| `bcm2710-rpi-3-b-plus.dtb` | the 3B+ | Its device tree; the firmware picks the file by the board's revision [D] |
| `bcm2712-rpi-5-b.dtb`, `bcm2712d0-rpi-5-b.dtb` | the Pi 5 | Its device tree, and the one the kernel package ships for the board's later chip revision [I]. The Pi 5 refuses a partition without a device tree for it (`os_check`) [D] |
| `bcm2710-rpi-3-b.dtb` | neither | The 3B's, the nearest board QEMU has. A 3B would boot the card too [I] |
| `overlays/overlay_map.dtb`, `overlays/vc4-kms-v3d.dtbo`, `overlays/vc4-kms-v3d-pi5.dtbo` | the Pi 5 | The one overlay `config.txt` names, for the display, and the map the firmware finds the Pi 5's variant of it in [D] |

The firmware and the radio's firmware come from Raspberry Pi's archive, as the kernel does: the pin now names `raspi-firmware` (1:1.20260915-1) and `firmware-brcm80211` (1:20260519-1~bpo13+1+rpt4) beside the kernel's packages, and the manifest has nothing else from there.

`config.txt` ([`boot/config.txt`](pi-card-layout-spike/boot/config.txt)):

- `arm_64bit=1`, `kernel=kernel8.img`, `initramfs initramfs8 followkernel`: for both boards.
- `[pi3]` `hdmi_force_hotplug=1`: the 3B+ shows the console on the firmware's own framebuffer (`bcm2708_fb`, built into the kernel), from the kernel's first line on.
- `[pi5]` `dtoverlay=vc4-kms-v3d`: the Pi 5 shows it through the kernel's display driver, as Raspberry Pi OS does. `vc4` is a module, so the initrd carries it (`KernelInitrdModules=drm/vc4/`), and the initrd grew from 36 MB to 46 MB. Whether the Pi 5 shows anything before that driver loads isn't known [B].

`cmdline.txt` is the real image's, with the screen as the console and without `quiet`, so a boot that stops shows where:

```
console=tty1 usrhash=<root hash> root=tmpfs rd.systemd.mount-extra=/sysroot/usr/share/factory/etc:/sysroot/etc:none:bind,x-initrd.mount systemd.show_status=yes consoleblank=0 systemd.gpt_auto=0
```

## The three cards

All three have the same three partitions at the same sectors, as mkosi laid them out, and the same boot files. `make-cards` makes them without root: mtools, from mkosi's tools tree, writes into the FAT file system where it lies in the image, and the MBRs are written byte by byte.

| Partition | First sector | Sectors | GPT type | MBR type on the hybrid card | MBR type on the MBR card |
|---|---|---|---|---|---|
| 1: boot, FAT32 | 2048 | 524288 (256 MiB) | EFI system partition | `0c`, in the first entry | `0c` |
| 2: `/usr`, EROFS | 526336 | 315896 (154 MiB) | `usr` (arm64) | not in the MBR | `83` |
| 3: `/usr`'s verity hashes | 842232 | 2512 (1.2 MiB) | `usr-verity` (arm64) | not in the MBR | `83` |

- **`card-gpt.raw`:** the image as mkosi made it. The MBR is the protective one: a single entry of type `ee`.
- **`card-hybrid.raw`:** the same card with 32 bytes of the MBR replaced. The first entry is the boot partition as FAT32 (`0c`), where every Raspberry Pi OS card has it. The second is the protective entry (`ee`), from sector 1 to the sector before the boot partition. That placement matters: Linux takes a disk for GPT only when it finds an `ee` entry starting at sector 1 (`is_pmbr_valid` in `block/partitions/efi.c`). `gdisk` and `sgdisk` put the `ee` entry first by default; here the boot partition is first, because that is where a 3B+ has always found it.
- **`card-mbr.raw`:** an MBR alone, both copies of the GPT gone. It is the control: it is the table every Raspberry Pi OS card has, so if a 3B+ doesn't boot this one, the fault is in the files, not the table.

The MBR card's command line names `/usr`'s partitions, by the MBR's disk signature, because systemd finds them by the root hash only on a GPT: `systemd.verity_usr_data=PARTUUID=5772656e-02 systemd.verity_usr_hash=PARTUUID=5772656e-03`. That is the inference of the spike before, now run: it works.

## The summary: on the screen, and on port 80

[`card-summary`](pi-card-layout-spike/mkosi/mkosi.extra/usr/libexec/wrenway-spike/card-summary), a shell script, with no login anywhere near it.

- **On the screen** (`wrenway-card-summary.service`, on the first virtual console): the boot's own lines until the boot is done, then the summary, drawn again every 5 seconds. On a screen 1280 pixels wide or wider it sets a 16 by 32 pixel font (Terminus, from `console-setup-linux`), and every line fits in 80 columns: readable in a photograph. The kernel has only its 8 by 16 font built in.
- **On port 80** (`wrenway-card-summary.socket`, one shell per request): `curl http://<address>/` gives the same summary with the details under it (the command line, the MBR's bytes, the partitions, the network devices' udev names and paths, the radio's modes and firmware files, memory, the boot's times, and the kernel's lines on the card, the network and the radio). `/dmesg` and `/journal` give those whole. The Ethernet port takes its address by DHCP (systemd-networkd), and the screen shows it.
- **Nothing that names the board is shown:** hardware addresses and serial numbers are replaced, on the screen and on port 80, so a summary can be pasted into the ticket. A photograph of the Pi 5's own diagnostics screen is another matter: it shows the board's serial number and hardware address [D].

The screen under emulation, booted from the hybrid card: [`pi-card-layout-spike/screen-raspi3b-hybrid.png`](pi-card-layout-spike/screen-raspi3b-hybrid.png).

```
 Wrenway card spike (#264)                                     up 1 min 25 s
 ----------------------------------------------------------------------------
 Board     Raspberry Pi 3 Model B
 Kernel    6.18.65+rpt-rpi-v8, 4096-byte pages, 4 CPUs
 Card      mmcblk0, 512M
 Table     GPT WITH A HYBRID MBR (MBR types 0c ee 00 00), Linux reads gpt
 /usr      VERITY YES: erofs, dm-verity status V, root hash 15234393735d...
           data and hashes on: mmcblk0p2 mmcblk0p3
 Ethernet  enx<address> (cdc_ether), link up, 10.0.2.15/24
 Radio     NONE FOUND
 Memory    69 MiB used of 916 MiB
 System    running, 0 units failed
 ----------------------------------------------------------------------------
 More:     curl http://10.0.2.15/   (and /dmesg, /journal)
```

The table is read from the card's own first two sectors (the MBR's four types, and the GPT's signature), and beside it is what Linux took it for. Verity is read from device-mapper: `V` is "no corruption seen", `C` would be a corrupted block.

## Under emulation

[`boot-card`](pi-card-layout-spike/boot-card) boots a card on QEMU's `raspi3b`, playing the firmware: it reads `kernel8.img`, `initramfs8` and `cmdline.txt` **from the card's own boot partition** (the spike before handed QEMU the files beside the image), and gives the card to QEMU as the SD card, grown to 512 MiB (QEMU takes only a power of two), which leaves a GPT's second copy away from the end, as on any real card. It then fetches the summary through a forwarded port, takes a picture of the screen, and stops. Three things QEMU gets that aren't on the card: the device tree (the kernel package's for the 3B with its `disable-bt` overlay, for a serial console), a serial console before the card's own, and the screen's size, which the firmware adds on a board.

| Card | Result |
|---|---|
| GPT | boots; `GPT, protective MBR (MBR types ee 00 00 00)`, Linux reads `gpt`; `/usr` on verity, status `V`; 73 MiB used; `running`, no unit failed |
| hybrid MBR | boots; `GPT WITH A HYBRID MBR (MBR types 0c ee 00 00)`, Linux reads `gpt`; the same otherwise; 71 MiB |
| MBR | boots; `MBR, NO GPT (MBR types 0c 83 83 00)`, Linux reads `dos`; the same otherwise; 71 MiB |

- **A boot takes 25 seconds** from starting QEMU to the summary answering, alone (systemd counts 19.5: kernel 3, initrd 7, userspace 9); 33 with three at once.
- **Each card is byte for byte what was written** after its boot, with `systemd.gpt_auto=0`. Without it, on the GPT and the hybrid card, systemd mounted the boot partition at `/boot` read-write (it is an EFI system partition on the disk `/usr` came from), and the card differed by one byte, the FAT's "in use" mark. The MBR card was never touched.
- **The radio line works:** with `modules_load=mac80211_hwsim` on the command line the summary shows `wlan0 (mac80211_hwsim), access point mode: yes`, and `wlan1`. `raspi3b` has no model of the board's own radio.
- **`systemd-repart` on the hybrid card** (`wrenway_spike.repart` on the command line; nothing on the cards asks for it): it added a 64 MiB ext4 partition after the three, moved the GPT's second copy to the card's end, exited 0, and **left the MBR as it was** (`0c ee 00 00`, byte for byte). The card booted again afterwards, with four partitions. On the GPT card it did the same and rewrote the protective entry to cover the whole card.
- **The network device's name isn't steady under QEMU:** the same emulated USB NIC came up as `enu1u1i1` (driver `cdc_subset`, named by its path) in most boots and as `enx<address>` (driver `cdc_ether`, named by its hardware address) in others. What the 3B+'s own port is named is for the board to show [B]; the summary's details give udev's path and names for it.

## What emulation cannot show

- **The firmware's own boot.** QEMU loads the kernel itself. Nothing ran the boot ROM, `bootcode.bin`, `start.elf` or the Pi 5's bootloader, so nothing read `config.txt`, picked a device tree, applied an overlay or parsed a partition table but Linux.
- **A GPT on a real 3B+**, the ticket's question. The three stages before the kernel (the ROM, `bootcode.bin`, `start.elf`) each read the card's table themselves [I].
- **The Pi 5 at all.** QEMU 8.2 has no model of it: its bootloader, its device tree, its display driver, its SD host and its Ethernet are all unseen.
- **The 3B+'s Ethernet chip and the radio,** on either board: `raspi3b` is a 3B with neither.
- **Memory on a board.** `raspi3b` reports 916 MiB; a 3B+ gives the firmware its share first.

## What the boards are to answer

Each card in the 3B+, then the Pi 5; the summary on the screen is the answer, and a card that doesn't boot is one too.

| The 3B+ boots | The card layout the image should have |
|---|---|
| the GPT card | The GPT as mkosi makes it, nothing added. `systemd-repart` at first boot as on the x86 box |
| only the hybrid and the MBR card | The same GPT with a hybrid MBR: 32 bytes written after mkosi, as `make-cards` does. `systemd-repart` leaves it alone (shown above) |
| only the MBR card | No GPT, so no `systemd-repart` and no lookup by root hash: another way to add partitions at first boot is needed |
| none | The fault is in the boot files or the kernel, not the table: read the 3B+'s green LED (4 flashes: `start.elf` not found; 7: the kernel not found [D]) |

The Pi 5 is expected to boot the GPT and the hybrid card [D]. The rest of what the boards answer is on the summary: `/usr` on verity on both, the Ethernet port's driver and name, the radio and its firmware, and memory in use on the 3B+.

## Seen on the way, for later tickets

- **A GPT card's boot partition is mounted at `/boot`, read-write, by itself** (above). The x86 image mounts its own read-only when live; the Pi image needs its own answer, since there is no boot loader to say which partition it booted from.
- **`raspi-firmware`'s package scripts copy the kernel to `/boot/firmware/`** in the build tree as they install. That directory isn't in `/usr`, so nothing of it reaches the card; the files the card needs are taken from `/usr/lib/raspi-firmware/`.
- **mkosi keeps only the firmware files a kernel module names.** `regulatory.db` wasn't in the first build (`cfg80211: failed to load regulatory.db`, with `wireless-regdb` installed), and is with `FirmwareFiles=regulatory.db*`. The radio's per-board files (`brcmfmac43455-sdio.raspberrypi,3-model-b-plus.txt` and its kin) were asked for the same way from the start (`brcm/*`, `cypress/*`); whether they would have been dropped wasn't tried [N].
- **The radio's firmware package carries both variants,** `cyfmac43455-sdio-standard.bin` and `cyfmac43455-sdio-minimal.bin`, and points the driver's name at the standard one. The map's choice, the one that holds 19 devices, is the minimal one: the image has to point the name there itself.
- **The image is 412 MiB,** 45 MiB more than the spike before: the two firmware packages are in `/usr` (154 MiB, from 110).
- **The 3B+ could give the firmware less memory:** `gpu_mem=16` selects the cut-down firmware (`start_cd.elf`, `fixup_cd.dat`), which the card would then have to carry [D]. Not tried [N].

## Run it again

```sh
docs/research/pi-card-layout-spike/build        # the image: 3 minutes, into target/pi-card-spike/image
docs/research/pi-card-layout-spike/make-cards   # card-gpt.raw, card-hybrid.raw, card-mbr.raw
docs/research/pi-card-layout-spike/boot-card target/pi-card-spike/card-hybrid.raw hybrid
```

`boot-card` leaves `summary.txt`, `screen.png` and `serial.log` in `target/pi-card-spike/emulated/<name>/`. `make-cards` needs `partx` (util-linux) on the host and nothing else that the image build doesn't.

## What was not run

- Any board: no card was written, and the card in the dev host's reader was left alone.
- The appliance itself on a card (the core, the HAL, the web UI): the cards carry the spike's small system, so the memory figure is that system's. The spike before measured the whole appliance at 150 MB under emulation.
- The cut-down firmware, a serial console on a board, the radio as an access point, and throughput.

## Sources

Raspberry Pi's documentation, from its repository (`raspberrypi/documentation`, branch `master`, as of 2026-12-19), and the bootloader's release notes (`raspberrypi/rpi-eeprom`, the same day):

- [The boot folder's contents](https://www.raspberrypi.com/documentation/computers/configuration.html#boot-folder-contents): what `bootcode.bin`, `start*.elf`, `fixup*.dat`, `cmdline.txt`, `config.txt`, the device trees and the kernel files are, and which boards use which.
- [`config.txt`'s boot options](https://www.raspberrypi.com/documentation/computers/config_txt.html#boot-options): `kernel`, `arm_64bit`, the two forms of a 64-bit kernel, `initramfs`, `os_check`; and [its conditional filters](https://www.raspberrypi.com/documentation/computers/config_txt.html#conditional-filters): `[pi3]`, `[pi5]`, `[all]`.
- [The boot sequence of the BCM2837-based boards](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html#boot-sequence): the ROM looks for `bootcode.bin` on the SD card first; "the boot ROM also now supports GUID partitioning", among the notes on USB drives.
- [The EEPROM boot flow](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html#eeprom-boot-flow): the Pi 5's bootloader is in its EEPROM and loads the kernel itself.
- [Setting up](https://www.raspberrypi.com/documentation/computers/getting-started.html): "MBR is a partitioning system used on the SD card".
- [The LED warning codes](https://www.raspberrypi.com/documentation/computers/configuration.html#led-warning-flash-codes) and [the boot diagnostics screen](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html#boot-diagnostics).
- The bootloader's release notes for the [Pi 4](https://github.com/raspberrypi/rpi-eeprom/blob/master/firmware-2711/release-notes.md) ("Add support GPT and Hybrid MBR partition tables", 2020) and the [Pi 5](https://github.com/raspberrypi/rpi-eeprom/blob/master/firmware-2712/release-notes.md) (the GPT's header is checked, and its second copy at the end of the device is used when the first is corrupt).
