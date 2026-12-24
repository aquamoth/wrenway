# The Raspberry Pi 5 is the second platform, on Raspberry Pi's kernel and its own boot

Wrenway runs on a bare Raspberry Pi 5 ([#261](https://github.com/aquamoth/wrenway/issues/261)), a tested platform for advanced testing, so that it runs on more kinds of devices; it is not the main target. Its image is the first platform's ([ADR 0001](0001-debian-ab-images-for-the-first-platform.md)) built for arm64: the same Debian 13 userland, the same Debian HAL, the same core and web UI, with `/usr` read-only and checked by dm-verity. What differs is the kernel and how the board boots it.

## Decision

- **The Pi 5 alone.** One image, for one board. Other Raspberry Pi models, other ARM boards and one card for several boards are out of scope.
- **Raspberry Pi's kernel, `linux-image-rpi-v8`, with 4K pages.** Debian 13's 6.12 can't run the Pi 5, and the newer kernel in trixie-backports has no thermal sensor, fan control, RTC or `tryboot` for it. Raspberry Pi's 16K-page kernel for the Pi 5 isn't taken: 4K pages are what the userland and the emulation ([#263](https://github.com/aquamoth/wrenway/issues/263)) were proven on. _Changed, 2026-12-24_ ([#415](https://github.com/aquamoth/wrenway/issues/415)): the image takes the newest there is as it is built, so its security fixes reach the router by themselves; it was named by its version before.
- **Only the kernel and the radio's firmware come from Raspberry Pi's archive,** pinned by an apt preference: the archive overrides several hundred of Debian's packages, and everything else stays Debian's. The board's own firmware is in its EEPROM, so the card holds none: no `bootcode.bin`, no `start*.elf`.
- **The board boots itself.** Its EEPROM firmware reads `config.txt`, the kernel (`kernel8.img`), the initrd (`initramfs8`), `cmdline.txt` and the board's device trees from the card's first partition, a FAT partition of the EFI system partition's type on a GPT. There is no UEFI, systemd-boot or unified kernel image on this platform: the EDK2 port for the Pi 5 is at end of support, and U-Boot has no driver for its Ethernet or USB. `cmdline.txt` carries the verity root hash of `/usr`, as the unified kernel image's command line does on the first platform.
- **The same Debian HAL,** with no HAL crate of its own: what the board needs differently (a built-in Ethernet port that isn't on PCI, an identity without SMBIOS, the radio as the LAN, `/var` on the card it booted from) is added to it where it already decides those things.
- **The hands-on lab boots the image under emulation on QEMU's `virt` machine,** playing the firmware: it reads what the firmware would from the image's boot partition and hands it to QEMU. No QEMU models a Pi 5. Raspberry Pi's kernel has no virtio, so the lab builds the virtio drivers as modules from the kernel's own sources and hands them over in an initrd of its own, appended to the image's; the image carries nothing of the lab's. It proves the arm64 userland, the shipped kernel's bridge, firewall and shaping, and the image's layout; it can't prove the firmware's boot, the Ethernet driver or the radio, which the bring-up on the board does.

## Considered options

- **Debian's own kernel** (6.12 in trixie, or trixie-backports'): can't run the Pi 5, or lacks its sensors, fan, clock and `tryboot`.
- **Raspberry Pi OS as the base:** a second distribution to follow, and its archive's overrides throughout the userland, which the first platform's packages and the behaviour suite don't test.
- **UEFI (the Pi 5's EDK2 port) or U-Boot,** for systemd-boot and a unified kernel image as on the first platform: EDK2 for the Pi 5 is at end of support, and U-Boot can't drive its Ethernet or USB.
- **QEMU's `raspi3b` for the lab** instead of `virt`: it boots the image with nothing added, but it is a Pi 3 with four Cortex-A53 cores and 1 GB fixed, USB NICs, and nothing of the Pi 5; `virt` takes the Pi 5's core, its memory, and as many NICs as the lab needs.

## Consequences

- A new Raspberry Pi kernel comes with the next build of the image. The lab reads which one an image has and builds its virtio modules for it (`xtask/src/lab/pi.rs`).
- `/usr` and its verity hashes are the first platform's slot A, for arm64; the boot partition stands where the EFI system partition is. How the card's layout takes updates (the firmware's `tryboot`) is left until updates exist on any platform. _Note, 2026-12-20:_ settled by [ADR 0014](0014-upgrades-are-signed-files-tried-once-by-the-platforms-own-boot.md) ([#315](https://github.com/aquamoth/wrenway/issues/315)): `autoboot.txt` on a partition of its own picks one of two boot partitions, one per slot, on a card flashed again for it.
- The bring-up on the board confirms what emulation can't: that the firmware boots the card, and that the Ethernet port and the radio come up.
