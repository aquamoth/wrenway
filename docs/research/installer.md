# How Wrenway installs itself from a stick onto the box's disk

This answers [Research: how Wrenway installs itself from a stick onto the box's disk](https://github.com/aquamoth/wrenway/issues/113), for map 4 in the blueprint ("The rest of the appliance image"). Each question below ends with a recommendation. What is still uncertain is listed at the end.

## How this was researched

- **Read in the repo:** [ADR 0001](../adr/0001-debian-ab-images-for-the-first-platform.md), "The image" and "Running it on the box from a USB stick" in [`development.md`](../development.md), map 4 in [`blueprint.md`](../blueprint.md), the alpha's run in [`design/testing.md`](../design/testing.md), and `image/` (mkosi.conf, `mkosi.repart/`, `image.extra/usr/lib/repart.d/`).
- **Read the sources Debian 13 ships:** systemd 257 (Debian 13 has `257.13-1~deb13u1`) at the `v257` tag: man pages and source. Newer systemd at `v262` and `main` for `systemd-sysinstall`. mkosi v26 (the version `cargo xtask image` pins). ParticleOS at commit [`d58b79c`](https://github.com/systemd/particleos/tree/d58b79cb8eedd32894227784d1c54f33f3364582) (2026-11-25).
- **Tried in plain QEMU** (KVM, OVMF, no root), marked **[tested]**. The "stick" was the alpha's debug image (`wrenway_0.1.0`, built with `cargo xtask image --debug`) on an emulated USB stick (`qemu-xhci` + `usb-storage`). The "box's disk" was an empty 32 GB emulated NVMe disk. Nothing ran on real hardware.
- **Measured** the shipped image's kernel image and `/usr` on the build computer, with the tools from mkosi's tools tree (Debian 13), marked **[measured]**.

## In short

1. **Mechanism:** a small installer of our own, run by the HAL, that calls Debian 13's `systemd-repart` with its own definitions directory. `CopyBlocks=auto` copies `/usr` and its verity partition from the running stick; the rest is made fresh. systemd now ships an installer, `systemd-sysinstall`, but only from systemd 261, which Debian 13 doesn't have. Name our definitions directory as sysinstall does, and switch to sysinstall once the platform's Debian ships it.
2. **Booting:** nothing new. mkosi's image already boots any UEFI x86 box with Secure Boot off, through the firmware's fallback path `EFI/BOOT/BOOTX64.EFI`.
3. **Choosing the disk:** in the web UI, not on the box's console. Offer the internal disks that can hold the layout, never the disk the box booted from. The owner confirms once that the chosen disk is erased.
4. **What gets written:** ADR 0001's layout at full size. One rule: the stick must be out before the installed box boots. Two image changes: add `e2fsprogs` and `dosfstools`, and make the image work with an empty `/var`.
5. **Size:** a 1 GB stick fits with room to spare. A 512 MB stick fits only with every saving below and no `/var` on the stick. Aim for 1 GB.
6. **Map 4:** this fits. The installer makes slot B as an empty partition at its full size, which is what `systemd-sysupdate` needs. The installed system finds its own disk through `/usr`, which is one more reason for the stick-out rule.

## 1. The mechanisms

### `systemd-repart` can be an installer

- `--empty=force` writes a fresh partition table and erases the disk ([systemd-repart(8), v257](https://github.com/systemd/systemd/blob/v257/man/systemd-repart.xml)).
- `CopyBlocks=auto` copies a partition block for block from the running system. For `Type=usr` it copies the partition behind `/usr`, and it "is capable of automatically tracking down the backing partitions for encrypted and Verity-enabled volumes". The man page says it is meant for "'self-replicating' systems, i.e. systems that are their own installer" ([repart.d(5), v257, line 382](https://github.com/systemd/systemd/blob/v257/man/repart.d.xml#L382)). It works for root, `/usr`, their verity partitions, the ESP (from `/efi` or `/boot`) and XBOOTLDR ([`resolve_copy_blocks_auto`, v257](https://github.com/systemd/systemd/blob/v257/src/repart/repart.c#L6935)).
- A partition made with `CopyBlocks=` takes the source partition's UUID unless `UUID=` is set ([repart.c, v257, line 7171](https://github.com/systemd/systemd/blob/v257/src/repart/repart.c#L7171)).
- `--copy-from=IMAGE` (since 255) makes a definition from every partition of a source disk. The copies keep their "same size, metadata and contents" ([systemd-repart(8), v257, line 541](https://github.com/systemd/systemd/blob/v257/man/systemd-repart.xml#L541)). This clones the stick 1:1, at the stick's sizes. It doesn't suit a small stick, since slot A must be 2 GiB on the box.
- `Minimize=best` shrinks a read-only file system's partition to its content ([repart.d(5), v257](https://github.com/systemd/systemd/blob/v257/man/repart.d.xml#L785)), and verity hash partitions honour it since 254 ([NEWS](https://github.com/systemd/systemd/blob/v262/NEWS)). `Compression=`, "internal compression in filesystems created offline", arrived in 257 ([NEWS](https://github.com/systemd/systemd/blob/v262/NEWS), "CHANGES WITH 257").

### systemd now ships an installer: `systemd-sysinstall`

- It is new in **systemd 261**, released 2026-06-19 ([NEWS, "CHANGES WITH 261"](https://github.com/systemd/systemd/blob/v262/NEWS); [v261 release](https://github.com/systemd/systemd/releases/tag/v261)). NEWS calls it "a simple, modern textual installer". It wraps Varlink calls to `systemd-repart`, `bootctl link`, `bootctl install` and `systemd-creds`, then asks to reboot.
- It reads its partition definitions from `/usr/lib/repart.sysinstall.d/` and falls back to `/usr/lib/repart.d/` ([systemd-sysinstall(8)](https://www.freedesktop.org/software/systemd/man/latest/systemd-sysinstall.html); [sysinstall.c, v262, line 1505](https://github.com/systemd/systemd/blob/v262/src/sysinstall/sysinstall.c#L1505)).
- It asks for the target disk (or takes it as an argument), checks it is big enough, asks whether to erase it or install alongside, asks whether to register the OS in the firmware's boot menu, shows a summary and asks for confirmation ([systemd-sysinstall(8)](https://www.freedesktop.org/software/systemd/man/latest/systemd-sysinstall.html)). Every prompt has a command-line switch, for unattended installs.
- 262 added a Varlink API, `io.systemd.SysInstall`, with progress notifications and a list of candidate disks "for installer frontends" ([NEWS, "CHANGES WITH 262"](https://github.com/systemd/systemd/blob/v262/NEWS)). 263-rc1 adds `--device-auto` ([NEWS on `main`, line 885](https://github.com/systemd/systemd/blob/main/NEWS#L885)).
- **Debian 13 can't run it.** Debian 13 has systemd 257, and trixie-backports has no systemd. Debian forky (the next stable) has 262 ([madison](https://qa.debian.org/madison.php?package=systemd&table=debian)).

### How ParticleOS installs

ParticleOS is systemd's own mkosi image, and builds Debian 13 too ([commit `d58b79c`](https://github.com/systemd/particleos/tree/d58b79cb8eedd32894227784d1c54f33f3364582)).

- **The stick holds less than the installed disk.** The build's [`mkosi.repart/`](https://github.com/systemd/particleos/tree/d58b79cb8eedd32894227784d1c54f33f3364582/mkosi.repart) has only the ESP, `/usr` (EROFS, `Minimize=yes`, `Compression=zstd`) and its verity and signature partitions. No slot B, no root.
- **The installed layout lives in the image's own `/usr/lib/repart.d/`.** There `/usr` and its verity are `CopyBlocks=auto` with fixed larger sizes, slot B is `Label=_empty`, and root and swap are made fresh ([`mkosi.extra/usr/lib/repart.d/`](https://github.com/systemd/particleos/tree/d58b79cb8eedd32894227784d1c54f33f3364582/mkosi.extra/usr/lib/repart.d)).
- **The kernel image has profiles:** "Live System" and "Installer". The installer profile boots straight into `system-install.target`. Both mask `systemd-repart.service`, so the stick itself is never repartitioned ([`mkosi.uki-profiles/`](https://github.com/systemd/particleos/tree/d58b79cb8eedd32894227784d1c54f33f3364582/mkosi.uki-profiles)).
- **The README's install steps:** write the image with `mkosi burn`, boot the stick's "Installer" profile, which runs `systemd-sysinstall`, then reboot into the disk ([README](https://github.com/systemd/particleos/blob/d58b79cb8eedd32894227784d1c54f33f3364582/README.md)).
- **On Debian 13 it takes systemd from elsewhere.** Its `obs-repos` and `obs-repos-stable` profiles add systemd's own builds from openSUSE's build service, built from systemd's `main` or stable branch (same README, "Using the OBS profile to fetch a newer systemd").

### Where `systemd-sysupdate` fits

It isn't an installer. It writes into partitions that already exist and are labelled `_empty`, and "cannot be used to create or remove partitions". The man page points to `systemd-repart` for making them ([sysupdate.d(5), v257, line 663](https://github.com/systemd/systemd/blob/v257/man/sysupdate.d.xml#L663)).

### Recommendation

- **Write a small installer of our own, run by the HAL**, the only privileged part ([ADR 0002](../adr/0002-only-the-hal-is-privileged.md)). It checks the chosen disk, runs `systemd-repart --definitions=/usr/lib/repart.sysinstall.d --empty=force --dry-run=no <disk>`, and reports progress to the core. This is the repart step of sysinstall, on Debian 13's systemd.
- **Don't take systemd from openSUSE's build service** to get sysinstall now. The whole point of Debian in ADR 0001 is its security support for every daemon, systemd included.
- **Keep the definitions where sysinstall looks for them**, in `/usr/lib/repart.sysinstall.d/`. When the platform moves to a Debian with systemd 261 or newer, the HAL can call sysinstall's Varlink API instead and keep the same definitions.
- **Don't use `--copy-from`.** It clones the stick at its own sizes, and the stick should be small.

## 2. Booting from the stick

- **What it needs:** a GPT disk with an ESP (FAT), and a boot loader at the firmware's fallback path `EFI/BOOT/BOOTX64.EFI` (UEFI spec, [3.5.1.1 "Removable Media Boot Behavior"](https://uefi.org/specs/UEFI/2.10/03_Boot_Manager.html#removable-media-boot-behavior); the page refused this research's fetch, so this rests on the spec's section title and on `bootctl`). `bootctl install` puts systemd-boot there "as the EFI default/fallback loader" ([bootctl(1), v257, line 201](https://github.com/systemd/systemd/blob/v257/man/bootctl.xml#L201)).
- **mkosi's image already has it.** The stick's ESP holds `EFI/BOOT/BOOTX64.EFI`, `EFI/systemd/systemd-bootx64.efi` and the kernel image in `EFI/Linux/` **[tested]**. OVMF booted it from the emulated USB stick with no boot entry of its own **[tested]**, and the alpha booted it on its real box ([`design/testing.md`](../design/testing.md)).
- **What the box needs:** UEFI boot (no legacy BIOS), Secure Boot off, and USB boot allowed. The firmware's one-time boot menu picks the stick.

### Recommendation

Change nothing for booting. At install, also register the internal disk in the firmware's boot menu with `bootctl install --esp-path=<the new ESP>`, which "is then added to the top of the firmware's boot loader list" ([bootctl(1), v257](https://github.com/systemd/systemd/blob/v257/man/bootctl.xml#L198)). Then the box prefers its disk over a stick left in. Untested here.

## 3. Choosing and confirming the disk

### What systemd does

- sysinstall asks `systemd-repart`'s `ListCandidateDevices` with `ignoreRoot` set, so the disk the running system is on is never offered ([sysinstall.c, v262, line 392](https://github.com/systemd/systemd/blob/v262/src/sysinstall/sysinstall.c#L392)). The list also leaves out zram and read-only devices, and devices without partition scanning ([repart-list-candidate-devices.c, v262](https://github.com/systemd/systemd/blob/v262/src/repart/repart-list-candidate-devices.c#L160)).
- `--device-auto` (263-rc1) picks a disk on its own "only if exactly one candidate remains", and "refuses to guess if the boot disk cannot be identified and excluded" ([NEWS on `main`](https://github.com/systemd/systemd/blob/main/NEWS#L885)).
- Debian 13's `systemd-repart --list-devices` lists the boot stick too **[tested]**. So on 257 we exclude it ourselves: the disk holding the partition behind `/usr`, and the disk holding the ESP the firmware booted from (`LoaderDevicePartUUID`).

### Recommendation

- **Install from the web UI.** A box may have no screen or keyboard, but at setup every box has a LAN port and the owner's browser. The box's screen only shows that the install runs.
- **Offer it only when the box runs from a stick** and at least one disk qualifies: a whole disk, writable, not zram, not the boot disk, and big enough for the layout (about 5.2 GiB plus room for `/var`).
- **The owner picks the disk and confirms once** that it is erased. Show what identifies it: its model, size and serial, and whether it holds partitions. Even a single candidate needs this confirmation, since it may hold another system. How it looks is for a prototype.
- **After the install, ask the owner to pull the stick.** The HAL reboots once the stick is gone (see the next section for why).

## 4. What gets written

### The experiment **[tested]**

The alpha's debug image ran from the emulated stick. These definitions went into `/run/sysinstall.d/`:

| File | Partition |
| --- | --- |
| `00-esp.conf` | `Type=esp`, `CopyBlocks=auto`, 512 MiB |
| `10-usr.conf` | `Type=usr`, `Label=%M_%A`, `CopyBlocks=auto`, 2 GiB |
| `11-usr-verity.conf` | `Type=usr-verity`, `Label=%M_%A`, `CopyBlocks=auto`, 64 MiB |
| `20-usr.conf`, `21-usr-verity.conf` | slot B: `Label=_empty`, 2 GiB and 64 MiB |
| `30-var.conf` | `Type=var`, `Label=wrenway-var`, `CopyBlocks=` from a fresh 512 MiB ext4 image on a third disk, `SizeMaxBytes=16G` |

Then `systemd-repart --definitions=/run/sysinstall.d --empty=force --dry-run=no /dev/nvme0n1`. What it showed:

- **`CopyBlocks=auto` found every source.** The ESP came from `/boot` (an automount on this image), `/usr` and its verity from behind `/dev/mapper/usr`. The labels came out as `wrenway_0.1.0`. The whole run took 9 seconds. Most of that was the 2.6 GB block copy, at the build computer's disk speed, not a real stick's.
- **The copies kept the stick's partition UUIDs**, for the ESP, `/usr` and its verity. `/usr` needs this: the kernel image finds its `/usr` by `usrhash=`, and the generator looks it up as `/dev/disk/by-partuuid/` with the first 128 bits of the hash, and the verity partition with the last 128 ([veritysetup-generator.c, v257, line 234](https://github.com/systemd/systemd/blob/v257/src/veritysetup/veritysetup-generator.c#L234)). The ESP doesn't need it.
- **The disk alone boots.** `/usr` came from the NVMe disk, `/var` was grown to 15.7 GiB at first boot by `systemd-growfs`, and the core, the HAL and nftables ran.
- **With the stick still in, it boots half from the stick.** The firmware booted the disk, and `/usr` came from the disk. But `/var` was the stick's: both disks have a partition labelled `wrenway-var`, and the kernel command line mounts `PARTLABEL=wrenway-var`. `/dev/disk/by-partuuid/` also pointed at the stick for `/usr`, and the boot loader's partition UUID matched both ESPs. Which disk wins is a race.
- **An empty `/var` breaks dnsmasq.** It failed with "cannot open or create lease file /var/lib/misc/dnsmasq.leases". The image relies on directories the packages put in `/var` at build time.
- **The image can't format anything.** It has no `mkfs.ext4` and no `mkfs.vfat`. That is why `/var` was copied from a ready-made image in this experiment.

### Recommendation

- **The layout on the disk is ADR 0001's, at full size:** a fresh ESP, slot A copied from the stick, slot B empty, and `/var` made at install, up to 16 GiB, so the disk's first boot needn't grow it.
- **The definitions**, in `/usr/lib/repart.sysinstall.d/`:

  ```ini
  # 00-esp.conf: a fresh ESP with a new partition UUID, so the firmware and the
  # boot loader can tell the disk's ESP from the stick's.
  [Partition]
  Type=esp
  Format=vfat
  CopyFiles=/boot:/
  SizeMinBytes=512M
  SizeMaxBytes=512M

  # 10-usr.conf, and 11-usr-verity.conf the same with Type=usr-verity and 64M.
  [Partition]
  Type=usr
  Label=%M_%A
  CopyBlocks=auto
  SizeMinBytes=2G
  SizeMaxBytes=2G

  # 20-usr.conf and 21-usr-verity.conf: slot B, Label=_empty, 2G and 64M.

  # 30-var.conf
  [Partition]
  Type=var
  Label=wrenway-var
  Format=ext4
  SizeMinBytes=512M
  SizeMaxBytes=16G
  ```

  `Format=vfat` with `CopyFiles=/boot:/` and `Format=ext4` are untested here, since the image can't format yet.
- **Add `e2fsprogs` and `dosfstools` to the image.** Together they add about 2.5 MB: `e2fsprogs` 1.5 MB with its libraries 0.6 MB, `dosfstools` 0.3 MB (Debian 13's installed sizes) **[measured]**.
- **Make the image work with an empty `/var`:** a `tmpfiles.d` line for each directory a daemon needs, `/var/lib/misc` first. A factory reset that empties `/var` needs the same.
- **The stick must be out before the installed box boots.** The HAL waits for the stick to go before it reboots, and the screen and the web UI ask for it. A stick put back in later brings the race back. That is rare and deliberate, so it gets a sentence in the docs, not a mechanism.
- **Then register the disk in the firmware** (section 2).

## 5. How small the stick can be

### What the alpha's image holds today **[measured]**

| Part | Size | What fills it |
| --- | --- | --- |
| kernel image (UKI) | 144 MB | the kernel 12 MB; mkosi's base initrd 33.5 MB (110 MB unpacked, the largest file udev's `hwdb.bin` at 12.9 MB); the boot screen 0.1 MB; the modules initrd 93 MB |
| the modules initrd | 93 MB | all 5,164 kernel modules (95 MiB) and 11 MiB of firmware |
| the rest of the ESP | 12.5 MB | `vmlinuz`, `config` and `System.map` again, from `CopyFiles=/boot:/` |
| `/usr`, EROFS | 341 MiB | no compression; kernel modules 116 MiB of it, firmware 19 MiB |

The modules initrd holds every module because `KernelInitrdModules=` isn't set. mkosi adds the modules initrd by default ([mkosi(1), v26, `KernelModulesInitrd=`](https://github.com/systemd/mkosi/blob/v26/mkosi/resources/man/mkosi.1.md#L1202)), and `KernelInitrdModules=default` would limit it to the list in [mkosi-initrd's config](https://github.com/systemd/mkosi/blob/v26/mkosi/resources/mkosi-initrd/mkosi.conf#L43), as ParticleOS does ([`mkosi.conf`](https://github.com/systemd/particleos/blob/d58b79cb8eedd32894227784d1c54f33f3364582/mkosi.conf)).

`/usr` repacked with Debian 13's `mkfs.erofs` 1.8.6, default settings **[measured]**:

| Compression | Size |
| --- | --- |
| none (today) | 341 MiB |
| lz4hc | 228 MiB |
| zstd | 223 MiB |
| lzma | 191 MiB |

Debian 13's kernel reads all four (`CONFIG_EROFS_FS_ZIP`, `_LZMA`, `_DEFLATE` and `_ZSTD` are set in its config) **[measured]**.

### What a small stick would hold

| Partition | Today | Trimmed |
| --- | --- | --- |
| ESP | 512 MiB | about 100 MiB: a kernel image of roughly 60 MB (estimate) |
| slot A, `/usr` | 2 GiB | about 225 MiB: `Minimize=best`, `Compression=zstd` |
| slot A, verity | 64 MiB | about 2 MiB: `Minimize=best` |
| slot B | 2 GiB | none: the installer makes it |
| `/var` | 512 MiB | none, or a little |
| **total** | **5.1 GiB** | **about 330 MiB, plus any `/var`** |

A "512 MB" stick holds about 488 MiB, and a "1 GB" stick about 953 MiB.

### Recommendation

- **Aim for a 1 GB stick.** It fits with room to grow. 512 MB fits only with every saving above and little or no `/var`, and the image will grow.
- **The savings, in order of size:**
  1. `KernelInitrdModules=default`, plus the box's own drivers: storage, USB, its NICs and its graphics for the boot screen. This takes the kernel image from 144 MB to roughly 60 MB (an estimate).
  2. `Minimize=best` and `Compression=zstd` on `/usr`, and `Minimize=best` on its verity.
  3. Leave slot B off the stick. The installer makes it on the disk.
  4. Stop copying `/boot`'s kernel files into the ESP.
- **The kernel image is then the same on the stick and the disk.** Slot A on the disk is the stick's minimized partition, copied into a 2 GiB partition.
- **Today's boot-time `repart.d` must shrink with it.** On a stick with no slot B, the boot-time definitions would ask for a 2 GiB slot B that doesn't fit. Keep only what boot should do (grow `/var`) in `/usr/lib/repart.d/`, and the full layout in `/usr/lib/repart.sysinstall.d/`. Untested.

## 6. How this fits map 4's A/B updates

- **Slot B is ready.** The installer makes it at its full size and labels it `_empty`, which is what `systemd-sysupdate` looks for ([sysupdate.d(5), v257, line 188](https://github.com/systemd/systemd/blob/v257/man/sysupdate.d.xml#L188)).
- **sysupdate finds the disk through `/usr`.** `Path=auto` means the disk of the root file system ([sysupdate.d(5), v257, line 655](https://github.com/systemd/systemd/blob/v257/man/sysupdate.d.xml#L655)). Our root is a tmpfs, so systemd falls back to the disk behind `/usr` ([blockdev-util.c, v257, line 858](https://github.com/systemd/systemd/blob/v257/src/shared/blockdev-util.c#L858)). If `/usr` came from a stick left in, an update would be written onto the stick. That is one more reason for the stick-out rule.
- **Each version's kernel image finds its own slot**, by the partition UUIDs its `usrhash=` implies. So an update must give slot B those UUIDs. ParticleOS does it with mkosi's split artifacts, whose file names carry the partition UUID as `@u` ([`mkosi.sysupdate/12-usr.transfer`](https://github.com/systemd/particleos/blob/d58b79cb8eedd32894227784d1c54f33f3364582/mkosi.sysupdate/12-usr.transfer); `@u` in [sysupdate.d(5), v257, line 353](https://github.com/systemd/systemd/blob/v257/man/sysupdate.d.xml)).
- **The same build serves the stick and updates.** The minimized `/usr` partition goes onto the stick and is the update's payload.
- **The slot size has room.** 2 GiB holds today's `/usr` six times uncompressed and about nine times with zstd. It still has to be settled before boxes get A/B updates, as the blueprint says.
- **The ESP holds both kernel images:** 2 × 144 MB today, about 2 × 60 MB trimmed, in 512 MiB.
- **Later, systemd 258's dissector removes the race.** With `mount.usr=dissect` the initrd finds `/usr` with the full image dissector, which handles versions and filters partitions by label ([NEWS, "CHANGES WITH 258"](https://github.com/systemd/systemd/blob/v262/NEWS)), and udev dissects only "the whole disk that we booted from" ([90-image-dissect.rules, v262, line 33](https://github.com/systemd/systemd/blob/v262/rules.d/90-image-dissect.rules#L33)). ParticleOS boots this way. It needs a Debian with systemd 258 or newer.

## What is uncertain

- **Real hardware:** nothing ran on the box. Not known: how long the copy takes from a real stick, whether the box's firmware takes a boot entry from `bootctl install`, and whether it boots an internal disk through the fallback path.
- **Untested steps:** `Format=vfat` with `CopyFiles=/boot:/` and `Format=ext4` on the box (they need the two packages), `bootctl install --esp-path=` onto a disk that isn't booted, a compressed `/usr`, and the shorter boot-time `repart.d` on a stick without slot B.
- **The trimmed kernel image's size** is an estimate. Whether the boot screen still shows from the start depends on the box's graphics driver being in the initrd. Debian's kernel has the EFI framebuffer built in (`CONFIG_FB_EFI=y`) but not `simpledrm`, and `i915` is a module.
- **Whether the install should keep the stick's `/var`.** This recommends a fresh `/var`, so the installed box starts at first boot with a new certificate. Offering the install before setup, at the doorway, avoids losing work; that is for a grilling.
- **When the platform gets systemd 261 or newer** depends on Debian's next stable release. sysinstall's API is new, and may still change.
