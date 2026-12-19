# Spike: Debian arm64 on Raspberry Pi's 4K kernel, with a verity /usr, under emulation

Findings for [#263](https://github.com/aquamoth/wrenway/issues/263), part of the map [#261](https://github.com/aquamoth/wrenway/issues/261). Everything here was run on the dev host on 2026-12-19, unless it is marked otherwise: an x86-64 computer with 32 threads, QEMU 8.2.2 from the distribution (`qemu-system-arm`, `qemu-user-static`), rootless podman, and the mkosi v26 that `cargo xtask image` fetches. No board was touched. The spike's files are beside this page, in [`pi-arm64-emulation-spike/`](pi-arm64-emulation-spike/); they are throwaway, and what they build goes to `target/pi-spike/`.

Marks: **[I]** an inference, not something that was run. **[N]** not run or not measured.

## Answer in short

- **Yes, it boots, and the whole appliance with it.** Debian 13 arm64 on `linux-image-rpi-v8` (6.18.65, 4K pages) mounts an EROFS `/usr` through dm-verity from `usrhash=` on the command line, with QEMU handed the kernel, the initrd and the command line and no UEFI. The repository's own image tree, built for arm64 with the core and the HAL cross-compiled, starts the same way: the core starts the HAL, the HAL converges, and `https://localhost/api/v1/system` answers.
- **But not on `virt` with the kernel as it ships.** The kernel has no virtio at all: no `VIRTIO_MMIO`, no `VIRTIO_PCI`, no `VIRTIO_BLK` or `VIRTIO_NET`, and no generic PCI host. On `virt` it reaches the initrd in 3 seconds, finds no disk, and drops to the emergency shell after 90.
- **Two ways work, and both were run:**
  1. **`virt`, with nine virtio modules built out of tree** from the kernel's own source and handed to QEMU in an initrd of the lab's own, appended to the image's. The image carries nothing of it.
  2. **QEMU's `raspi3b` machine,** with the image as it is: the kernel's own device tree for the board with its `disable-bt` overlay applied, the image as the SD card, USB NICs. Nothing is added to the kernel.
- **A boot takes 20 to 25 seconds** to a root prompt for a small image, and **27 to 37 seconds for the whole appliance** (27 on `virt`, 34 to 37 on `raspi3b`), with four emulated CPUs.
- **The CPU model is `cortex-a76`** (the Pi 5's) or `cortex-a72`. **Never `max` on QEMU 8.2:** this kernel panics on it, in 6 boots of 9.
- **mkosi builds the arm64 image on the x86-64 host without root,** in 2½ minutes, once `qemu-user-static` is installed. Only the four kernel packages came from Raspberry Pi's archive.
- **The core and the HAL cross-compile** in the Debian 13 container the x86-64 build already uses, in 1¼ minutes, and run on the image's glibc.
- **The kernel carries `mac80211_hwsim`** as a module. Two radios in one guest associated with WPA2.

## The kernel

`linux-image-rpi-v8` is a metapackage: version `1:6.18.65-1+rpt1` depends on `linux-image-6.18.65+rpt-rpi-v8` and `linux-base-rpi-v8`, and those on `linux-base-6.18.65+rpt-rpi-v8`. Read from the package's own `/boot/config-6.18.65+rpt-rpi-v8`:

| | |
|---|---|
| Pages | `ARM64_4K_PAGES=y`, 39-bit virtual addresses. `getconf PAGESIZE` in the guest says 4096 |
| virtio | none: `VIRTIO_MMIO` and `VIRTIO_PCI` are not set, and `VIRTIO`, `VIRTIO_BLK`, `VIRTIO_NET` don't appear. The package has no virtio module but a vsock helper |
| PCI | `PCI=y` with Broadcom's host only (`PCIE_BRCMSTB=y`); `PCI_HOST_GENERIC` is not set, so `virt`'s PCI bus isn't there either |
| What `virt` does have | built in: the PL011 console (`ttyAMA0`), both GICs, the timer, PSCI (power off works). Not set: the PL031 clock, `FW_CFG_SYSFS`, `DRM_VIRTIO_GPU`, `DRM_BOCHS`, `DRM_SIMPLEDRM` |
| Verity and `/usr` | `DM_VERITY=m`, `BLK_DEV_DM=m`, `EROFS_FS=m` with `EROFS_FS_ZIP_ZSTD=y`. All three must be in the initrd |
| Disks | built in: SD and eMMC hosts (`MMC_BCM2835`, `MMC_SDHCI_BRCMSTB`), NVMe, USB storage and UAS, ext4, vfat |
| Initrd | `RD_ZSTD=y`. Modules are compressed with xz; Debian's kmod loads them |
| Network | `BRIDGE=m` with `BRIDGE_VLAN_FILTERING=y`, `VLAN_8021Q=m`, `NF_TABLES=m`, `NET_SCH_HTB=m`, `NET_SCH_CAKE=m`, `NET_SCH_FQ_CODEL=m`, `IFB=m`, `WIREGUARD=m` |
| Wi-Fi | `MAC80211_HWSIM=m`, `BRCMFMAC=m` |
| Modules | `MODVERSIONS=y`, not signed, so a module built against the headers package loads |

The earlier lead, that the Pi 5-only kernel has virtio as modules, doesn't hold for this version: in the source package, neither `bcm2711_defconfig` nor `bcm2712_defconfig` mentions virtio. The Pi 5-only binary package wasn't opened **[N]**.

**The pin.** Raspberry Pi's archive for trixie lists 1,533 arm64 packages, among them its own `initramfs-tools` and `firmware-brcm80211`. With [this preference](pi-arm64-emulation-spike/mkosi/mkosi.sandbox/etc/apt/preferences.d/raspberrypi.pref) (everything from that origin at priority -1, then `linux-image-rpi-v8`, `linux-image-*-rpi-v8`, `linux-base-rpi-v8` and `linux-base-*-rpi-v8` at 500), the image's manifest has exactly those four packages from it, and Debian's `initramfs-tools`, which the kernel depends on. The real image will add the board firmware and the radio firmware to the pin. The archive key came from its keyring package (`raspberrypi-archive-keyring_2025.1+rpt1_all.deb`), checked against the SHA-256 the archive's own index lists.

## The image, built by mkosi without root

[`build`](pi-arm64-emulation-spike/build) runs the cached mkosi v26 and its tools tree on [`mkosi/`](pi-arm64-emulation-spike/mkosi/): `Architecture=arm64`, `Bootloader=none`, `UnifiedKernelImages=no`, and `SplitArtifacts=kernel,initrd,roothash`. The partitions are the real image's `/usr` and verity definitions, unchanged, after an empty FAT partition.

- **It works rootless.** mkosi runs each package's scripts inside the arm64 tree through the user-mode emulator. `qemu-user-static` registers itself with the kernel's `binfmt_misc` with the `F` flag, so the emulator is found inside mkosi's sandbox and inside containers with nothing more to set up. Rootless `podman run --arch arm64` works for the same reason.
- **Time:** 2 min 19 s the first time, packages downloaded, and 2 min 37 s the second. Installing the packages under emulation is most of it. mkosi's incremental cache wasn't tried **[N]**.
- **What comes out:** the disk image (367 MiB: 256 MiB FAT, 110 MiB `/usr`, 0.9 MiB verity hashes), and beside it `.vmlinuz` (10 MB, a gzipped `Image`, which QEMU's `-kernel` takes), `.initrd` (36 MB) and `.roothash`.
- **The initrd** is mkosi's default one for arm64, and `KernelInitrdModules=default` puts `dm-mod`, `dm-bufio`, `dm-verity` and `erofs` in it with nothing named. It is two zstd archives with padding between them; the second is the kernel modules and their index (4 MB).
- **No UEFI is involved.** `usrhash=` is all the initrd needs: systemd's generators derive both partitions' UUIDs from the hash and wait for them by `/dev/disk/by-partuuid/`. That lookup needs a GPT. On a card with an MBR, the command line would have to name both partitions itself (`systemd.verity_usr_data=`, `systemd.verity_usr_hash=`) **[I]**.
- **The FAT partition is empty.** QEMU was handed the files mkosi wrote beside the image, not files read from that partition. Filling it, with `cmdline.txt` holding a hash that is known only after `/usr` is built, is the image slice's to do **[N]**.

The command line used: `usrhash=<hash> root=tmpfs rd.systemd.mount-extra=/sysroot/usr/share/factory/etc:/sysroot/etc:none:bind,x-initrd.mount console=ttyAMA0`, the real image's with the console changed.

## Way 1: `virt`, with the lab's own virtio modules

Without them, on `virt` ([`boot-virt`](pi-arm64-emulation-spike/boot-virt) with an empty lab initrd): the kernel and the initrd are up after 3 seconds, the generators report the two partitions they wait for, no block device ever appears, and the initrd gives up after 1 min 30 s.

[`virtio-modules/`](pi-arm64-emulation-spike/virtio-modules/) builds what is missing as external modules against the kernel's headers packages, from Linux 6.18.65's own files. The archive's source package is the released kernel with Raspberry Pi's changes as one patch beside it, and that patch touches none of these files, so they are the upstream ones unchanged.

- **Nine modules, 86 KB compressed:** `virtio`, `virtio_ring`, `virtio_mmio`, `virtio_blk`, `virtio_net`, `virtio-rng`, `failover` and `net_failover` (which `virtio_net` links to), and `virtio_anchor_mod`, a two-line wrapper: `virtio_anchor.c` is built into a kernel that has virtio, and here it has to be a module.
- **Built in a Debian 13 arm64 container** under emulation, in 5 to 6 minutes, nearly all of it installing gcc and the headers; the compile is seconds. A cross-build from x86-64 wasn't tried **[N]**.
- **Handed over as an initrd of the lab's own** ([`lab-initrd`](pi-arm64-emulation-spike/lab-initrd), 200 KB): the modules and a module index made by `depmod` over the image's initrd modules plus these. QEMU's `-initrd` gets the image's initrd with this one appended; a later archive's files replace an earlier one's. udev loads all of them in the initrd, and they stay loaded after the switch to the real root, whose `/usr` doesn't have them.
- **They taint the kernel** as out-of-tree modules, and have to be built again for every kernel version.
- **Only virtio over MMIO.** `virtio-blk-device`, `virtio-net-device` and `virtio-rng-device` work. Nothing on `virt`'s PCI bus can, and there is no screen: the kernel has no driver for any graphics device `virt` offers **[I]**.

What ran in the guest on `virt` (`-cpu cortex-a76 -smp 4 -m 1024`, `gic-version=3`):

- `/usr` is `/dev/mapper/usr`, EROFS, read-only; the device is `CRYPT-VERITY-…-usr` over the image's second and third partitions. `systemctl is-system-running` says `running`.
- **Verity checks.** With 4 KiB of the `/usr` partition overwritten on the disk, the box still boots, and reading every file under `/usr` fails on exactly one, with `device-mapper: verity: … data block 15360 is corrupted`: the block that was overwritten.
- `bridge`, `8021q`, `sch_htb`, `sch_cake`, `sch_fq_codel`, `ifb`, `nft_ct`, `nft_nat`, `nft_masq`, `wireguard` and `veth` load. A bridge with VLAN filtering takes a virtio NIC as a port, HTB with cake under it attaches to the other, and an nftables ruleset with a forward chain and masquerade loads.
- A virtio NIC gets an address from QEMU's DHCP server and pings its gateway.
- **`modprobe mac80211_hwsim radios=2`** gives `wlan0` and `wlan1`. hostapd on one (WPA2-PSK, channel 1) and wpa_supplicant on the other associate: `iw dev wlan1 link` says connected, and the station shows in hostapd's list. The lab's own arrangement, one radio per guest with vwifi carrying the frames between guests, wasn't run: it needs vwifi built for arm64 **[N]**.

## Way 2: `raspi3b`, with nothing added

QEMU 8.2 models the Raspberry Pi 3 Model B (`raspi3b`: four Cortex-A53, 1 GB), not the B+, and no Pi 4 or 5. [`boot-raspi3b`](pi-arm64-emulation-spike/boot-raspi3b) gives it the same kernel, initrd and command line, a device tree with `-dtb`, a copy of the image as the SD card, and `usb-net` NICs.

- **The device tree needs the `disable-bt` overlay.** With the kernel package's `bcm2710-rpi-3-b.dtb` as it is, the box boots from the card, but the PL011 serial port belongs to Bluetooth and the mini UART doesn't probe under QEMU, so there is no console. `fdtoverlay` with the package's own `overlays/disable-bt.dtbo` gives a tree where the PL011 is `ttyAMA0`. The firmware does this on a board when `config.txt` says `dtoverlay=disable-bt`; QEMU doesn't read `config.txt`.
- **The upstream-named tree doesn't work.** With `bcm2837-rpi-3-b.dtb` the console is there, but the SD host's DMA mapping fails with a kernel warning, and `/usr` never appears.
- **QEMU's SD card takes only a size that is a power of two,** so the script grows its copy of the image to 512 MiB. The kernel then says the backup GPT isn't at the end of the disk, and boots.
- **What ran:** `/usr` on verity from `mmcblk0p2` and `mmcblk0p3` through the board's real SD host driver; the model reads `Raspberry Pi 3 Model B`; `nproc` is 4 and there is 916 MB of memory; a USB NIC (`cdc_ether`, loaded from `/usr`) gets an address by DHCP and pings; two USB NICs both appear; `/dev/fb0` exists; power off ends QEMU.
- **What isn't there:** the Wi-Fi chip (`mmc1` times out a few times at boot), the 3B+'s own Ethernet chip, and anything of the Pi 5. What the screen shows wasn't looked at **[N]**. The USB NIC's speed wasn't measured **[N]**.

## How long a boot takes, and the CPU model

Wall-clock seconds from starting QEMU to a root prompt on the serial console, with systemd's own total (`systemd-analyze`: kernel, initrd, userspace) in brackets. Three boots each, one at a time, of the small image on `virt` with 1 GB.

| `-cpu`, `-smp` | To a prompt | Outcome |
|---|---|---|
| `cortex-a76`, 4 | 21.0, 24.4, 21.9 (18.9, 22.3, 19.5) | boots |
| `cortex-a72`, 4 | 19.9, 19.6, 19.8 (17.9, 17.6, 18.0) | boots |
| `cortex-a53`, 4 | 24.7, 25.2, 21.6 (22.5, 22.9, 19.7) | boots |
| `cortex-a76`, 2 | 26.2, 30.0, 24.0 | boots |
| `cortex-a76`, 1 | 33.6, 37.9, 33.7 | boots |
| `max`, 4 | | kernel panic, 3 of 3 |
| `max,pauth-impdef=on`, 4 | 24.6 | kernel panic, 2 of 3 |
| `max,pauth=off`, 4 | 14.7, 24.5 | kernel panic, 1 of 3 |

- Of a boot on `cortex-a76` with four CPUs, the kernel takes 1½ to 2 seconds, the initrd 7 to 10, and userspace 9 to 11.
- **The small image on `raspi3b`:** 24.7 (22.1).
- **The whole appliance** (below): 26.5 and 27.9 on `virt` (22.7, 23.8); 33.9 and 37.1 on `raspi3b` (28.1).
- **The panic on `max`** is in the kernel's `__memset`, called from `load_module`, at one of the memory-set instructions (FEAT_MOPS) that `max` offers and this kernel uses when it finds them: `Unable to handle kernel paging request`, then `Attempted to kill init`. Whether the fault is QEMU 8.2's or the kernel's wasn't looked into **[N]**. The named Cortex models have no such instructions and never panicked, in more than 20 boots.
- Pointer authentication was the lead's reason to avoid `max`. With it off, one boot took 14.7 seconds and another 24.5: too few, and too far apart, to say what it costs. `max` isn't usable either way.
- The same boot under KVM wasn't measured, so "ten times slower than KVM" is neither confirmed nor refuted **[N]**. Network throughput under emulation wasn't measured on either machine **[N]**.

## The core and the HAL for arm64

[`build-programs`](pi-arm64-emulation-spike/build-programs) is `cargo xtask image`'s own container (`rust:1.98.1-slim-trixie`, the same digest) with three additions: trixie's `gcc-aarch64-linux-gnu` and `libc6-dev-arm64-cross`, `rustup target add aarch64-unknown-linux-gnu`, and `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc`. Then `cargo build --release --locked --target aarch64-unknown-linux-gnu`.

- **It builds with nothing else changed,** `ring` and the bundled SQLite included: the `cc` crate finds the cross compiler by its name. 1 min 18 s in all with the crates already downloaded, 1 min 02 s of it cargo. The rest installs the cross compiler and the target, which the container doesn't keep: the real build would install them each time, or build on an image of its own that has them.
- **The programs link against trixie's glibc,** the image's: the cross compiler's C library is trixie's own glibc 2.41 (`libc6-dev-arm64-cross` 2.41-11cross1), and the image has 2.41-12+deb13u6. `ldd` in the guest resolves `libc.so.6`, `libm.so.6` and `libgcc_s.so.1`, and nothing else.
- Building natively in an arm64 container under emulation would work too, and wasn't tried: every compiler would run emulated **[N]**.

**The whole appliance.** [`build --shipped`](pi-arm64-emulation-spike/build) builds [`mkosi-shipped/`](pi-arm64-emulation-spike/mkosi-shipped/): the repository's `image/` tree as it is (its package list, `mkosi.extra`, `image.extra`, the debug profile's files, `mkosi.finalize`), with Raspberry Pi's kernel in place of Debian's, no boot loader, and the cross-compiled programs and the web UI as an extra tree. 4 min 37 s, 225 packages, a 453 MiB image. Booted with the real image's command line (`quiet loglevel=3 audit=0 splash … systemd.machine_id=firmware`):

- **On `virt`:** `systemctl is-system-running` says `running`, no unit failed, `wrenway-core`, `wrenway-hal` and `nftables` are active, the core picked its subnets and the HAL wrote networkd's files, made the `lan` bridge and started Unbound, `/var` is the RAM drive (the box runs live), and `curl -k https://localhost/api/v1/system` answers `{"status":{"version":"0.1.0","live":true,"disks":[]}}`.
- **On `raspi3b`:** the same state (`running`, no unit failed, the core and the HAL active, the `lan` bridge, `/var` in memory), and `https://localhost/` answers 200.
- 150 MB of 980 MB is in use once it is up.

## Which machine for the lab

| | `virt` with the lab's modules | `raspi3b` |
|---|---|---|
| The kernel | the shipped one, plus nine out-of-tree modules, tainted | the shipped one, nothing added |
| The device tree | QEMU's own | the kernel package's, for the board, with one overlay |
| The disk | virtio | the SD card, through the board's SD host driver |
| NICs | virtio over MMIO, up to 32 devices | USB, on the board's USB controller, as the 3B+'s Ethernet is |
| **The HAL's ports** | **none found:** virtio-MMIO NICs sit on neither PCI nor USB, so the general rule numbers nothing. The HAL logs `ports: none` | found by the general rule: `ports: 1 = enu1u1i1, 2 = enu1u2i1` |
| CPUs and memory | any; `cortex-a76` is the Pi 5's core | four Cortex-A53 and 1 GB, fixed: the 3B+'s |
| The screen | none | a framebuffer (`/dev/fb0`) |
| Upkeep | the modules are built again for every kernel version | a device tree overlay to apply, and the card's size to round up |
| A boot of the appliance | 27 s | 34 to 37 s |

- **`raspi3b` is the closer one to the 3B+,** needs nothing foreign in the kernel, and is the only one of the two where the HAL finds its ports as it is. What isn't known is whether its emulated USB NICs are fast and steady enough for the lab's checks: measure that first.
- **`virt` is the freer one,** and the only way to more memory, more CPUs or a Pi 5-like core. It costs the module build and, as the HAL is today, a port table of its own for NICs that sit on no bus.
- Booting Debian's own arm64 kernel in the lab would need neither, and would prove the userland only, not the shipped kernel. Asking Raspberry Pi to enable virtio in `bcm2711_defconfig` is the other way out, and nothing here depends on it.

## Seen on the way, for later tickets

- **`systemd.machine_id=firmware` gives a new machine ID at every boot** on both machines: two boots of the same image gave two IDs. Neither has SMBIOS, and a board has none either **[I]**. The identity ticket needs another source.
- **`regulatory.db` isn't in the image:** the kernel logs `Direct firmware load for regulatory.db failed` whenever `cfg80211` loads. The package list has no `wireless-regdb`.
- **The Pi 5's Ethernet sits on neither PCI nor USB as the HAL reads it [I]**, like `virt`'s NICs. Whether the general rule finds it is for the bring-up to see.
- **`dtoverlay=disable-bt` in the real `config.txt`** would make the board's device tree the one the lab boots, and put the debug image's serial console on the header's pins **[I]**.
- **mkosi's kernel-modules initrd carries far more than booting needs** with `default` alone (btrfs, xfs, RAID, 4 MB in all). The real image's list will name what it needs, as the x86-64 one does.
- **A container can fail to start on a busy dev host** with `unable to join session keyring: disk quota exceeded`: while another session ran the behaviour suite, the user had 189 of the kernel's 200 keys. It started on the next try.

## What was not run

- No board, no firmware boot, no real Ethernet or radio driver.
- The 3B+ itself and the Pi 5 have no model in QEMU 8.2: the nearest is the 3B.
- The boot partition's files: QEMU got the kernel, the initrd and the root hash from beside the image.
- vwifi for arm64, and the lab's switches and computers around the box. The shared lab was left alone.
- Throughput, and the same boots under KVM.
- The Pi 5-only kernel package, a cross-build of the virtio modules, mkosi's incremental mode, and the cause of the panic on `-cpu max`.
