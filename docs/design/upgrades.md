# Upgrades and fallback

How a box takes a new system version and falls back from a bad one, on every platform, with the Raspberry Pi 5 in full. Settled by [Grilling: upgrades and fallback on the Raspberry Pi 5, through tryboot](https://github.com/aquamoth/wrenway/issues/315), on top of the x86 USB upgrade ([#310](https://github.com/aquamoth/wrenway/issues/310)). Why: [ADR 0014](../adr/0014-upgrades-are-signed-files-tried-once-by-the-platforms-own-boot.md). Vocabulary is in [`CONTEXT.md`](../../CONTEXT.md). Built in #315: the box's side is `wrenway-upgrade` (`crates/debian-hal/src/bin/`), its decisions in `crates/debian-hal/src/firmware.rs`; the file's format is `crates/upgrade-file/`.

## The owner's view

- **An upgrade is a file.** The owner copies `wrenway-1.2.0-rpi5.img.zst`, the same file that installs one, onto any USB stick formatted FAT (FAT32, as sticks come; other files beside it are fine), plugs it into the running box, and presses **Upgrade to 1.2.0** on the Settings tab. Nothing is booted from the stick and nothing is flashed but the box's own other slot. The box also fetches the same file itself, from the project's releases ("Releases and automatic updates", below); later it comes from a browser upload too (for disaster recovery). All three end in the same steps below.
- **The box restarts into the new version on trial.** It keeps it once the trial passes, without asking anyone. It falls back to the version it ran before, with the configuration that version had, when a check fails or when it restarts for any reason before the trial passed.
- **Going back is one step.** From the Settings tab the owner can go back to the version the box ran before, at any time until the next upgrade overwrites it, with that version's configuration as it was then. Changes made since are lost, and the confirmation says so.
- **A version the box fell back from or went back from is withheld** from automatic upgrades until a newer one exists or the owner upgrades to it again by hand.
- **The firmware and the configuration go back separately.** A fallback or going back changes both: the other slot holds the version and its configuration as they were. A rollback of the configuration (History, the confirm window) never changes the version. Rolling the configuration back to a revision made before the upgrade is out of scope for now.

What the Settings tab shows, one line per state, and Home as cards, first on the tab (#315, the owner's call, after the first real board):

| State | Settings | Home |
| --- | --- | --- |
| A stick holds a newer file the box takes | **Upgrade to 1.2.0** | the same, a card |
| A stick holds a file the box refuses | "wrenway-1.2.0-x86-64.img.zst is for another router" (or "isn't signed", "is older than this version", "needs the card written again") | nothing |
| A newer release of the ring the owner follows | **Upgrade to 1.2.0** | nothing |
| No newer release | "Up to date", "The newest stable version is 1.1.0" when that is older, or "No stable version yet" | nothing |
| The releases can't be had | "Couldn't look for new versions since" and when it last could | nothing |
| On trial | "1.2.0 is on trial" and **Go back to 1.1.0** | "1.2.0 is on trial", amber, opening Go back |
| Kept, the previous version still there | **Go back to 1.1.0**, confirmed by "Settings changed since the upgrade are lost." | nothing |
| Fell back | "1.2.0 didn't pass its trial", red | the same, red, "The router went back to 1.1.0.", until **OK** on that browser |

**While it writes, the upgrade takes the whole screen** of every signed-in page, whichever started it, so nobody changes the router meanwhile: "Upgrading to 1.2.0", the percent, and **Cancel**. Then "Restarting…", and, on a box with a Wi-Fi of its own, "If this device leaves the Wi-Fi Copper Den, join it again.", until the router answers again: the page then loads afresh onto Home. A failure says "1.2.0 couldn't be written" and why, with **Back**. **Cancel** (`DELETE /api/v1/system/firmware/upgrade`) stops the writing at its next mebibyte, as any failure would stop it, and the job ends `cancelled`: the box runs on as it was, the file offered again. Once the slot is written whole it is too late (409 `not_writing`). The HAL signals the program (SIGUSR1) rather than stopping its unit, which refuses a manual stop: a stop could cut `sgdisk` short in the disk's partition table.

## Releases and automatic updates

Built in [#399](https://github.com/aquamoth/wrenway/issues/399), the time of day in [#475](https://github.com/aquamoth/wrenway/issues/475). The settings, on the Settings tab under the version, are all in the configuration, so a change is a revision, and the root account's alone:

- **Releases: Stable, Nightly or Canary** ([the rings](../development/release.md)), Stable unless changed. The router follows that ring alone. A release candidate is in none of them. Changing the ring never takes the router to an older version: following one that is behind, it waits for a newer version there, and the tab says where that ring is.
- **Automatic updates**, on from the start and shown on setup's last page: one switch for the router, its plugins, and the switches and access points it adopted.
- **Update at**, under the switch while it is on: the time of day they begin, 03:00 unless changed.
- **Time zone**, a row of its own among the everyday ones, since schedules and usage follow it too. It is the browser's that saved the admin password; the owner may choose another. When none is known, since the browser couldn't tell or named one the router doesn't know, Settings and setup's last page say "Choose a time zone", and the router runs on UTC until then.

**Finding a release.** The router fetches the list of releases when an owner opens the Settings tab, and when it updates itself; never on its own otherwise. The list is GitHub's own and isn't signed: it only says what to fetch. What makes a file good is what makes one on a stick good, plus that it holds the version it was listed as and is for this box (`Firmware.takes`).

**Fetching.** The core streams the file into its cache on `/var`, a gigabyte at most, when there is room, checks its length, its SHA-256 and its manifest's signature, and hands the HAL its path; the HAL checks it all again as it does a stick's. The upgrade is one job, whose first half is the fetching. A download that breaks off, or is cancelled, leaves nothing and changes nothing.

**By itself**, from the time chosen and for two hours, by the clocks at home, once the router is activated. That is the night here, whenever it is; one begun before midnight goes on past it. A time the clocks skip as they go forward is an hour later that day, and one that comes twice as they go back counts the first time. A time or a time zone chosen while it is that time counts from the next day, so choosing never restarts the router:

1. **The plugins first**, one at a time, each with its own trial ([`plugins.md`](plugins.md)).
2. **Then the switches and access points it adopted** ([#416](https://github.com/aquamoth/wrenway/issues/416), [ADR 0021](../adr/0021-the-router-upgrades-what-it-adopted.md)), one at a time, the farthest from the router first: fixes on Stable, also new release lines Wrenway was tested with on Nightly, everything on Canary. One that fails ends it for them that night, and its version is left alone from then on.
3. **Then Wrenway**, if its ring has a newer version that isn't withheld. A stable release waits three days after it was published, so that a bad one can be withdrawn; the owner may take it at once by hand.

A release's **rebuild** holds the same Wrenway on packages with their security fixes ([`release.md`](../development/release.md#rebuilds-with-security-fixes)): `1.2.0.1` after `1.2.0`, `0.1.21-canary.1` after `0.1.21-canary`. It is one more file in the same release, so the router reads the versions there are from the files' names. It is taken the next night: Stable's three days count from the release. A router on another release that withholds any build of `1.2.0` doesn't take its rebuilds by itself, since they hold the Wrenway it fell back from; one that runs a build of `1.2.0` still does, all but the one it withholds.

Nothing begins while a confirm window is open, a job runs, or a plugin or Wrenway is on trial. What couldn't be fetched is tried again that night, ever less often, and the next night. An upgrade an owner cancels isn't tried again that night.

**A quiet night.** An upgrade at 03:00 may find nobody using the internet for hours, so its trial goes on until somebody does (step 3 below). A restart meanwhile, by a power cut, falls back, which says nothing against the version. So the trial leaves a mark (`/var/lib/wrenway-upgrade/quiet`) while the version has been healthy for its three minutes and only waits for a device: the first fallback with that mark withholds nothing, and the version is tried again the next night. The second one withholds it.

The core's side is `crates/core/src/releases.rs` (the list, which release, when) and `crates/core/src/engine/releases.rs` (the doing).

## The trial

What keeps a new version, the same on every platform:

1. **It starts.** Within 5 minutes of boot the health checks pass for the first time, or the box restarts, and so falls back.
2. **It stays healthy.** The checks are #310's: the core and the HAL run, both firewall forward chains are loaded, the LAN has its address, and the core's local HTTPS API answers. Any failure restarts the box at once, and so falls back, for as long as the trial runs.
3. **It routes.** At least one connection has been forwarded between the LAN side and the WAN with traffic both ways: a packet forwarded in a connection's reply direction, counted by a named counter the HAL keeps in its forward chain. The router's own traffic doesn't count, and what lies beyond the WAN doesn't matter: a private upstream network counts as the internet does. Nothing is sent to prove it; the household's own traffic does.
4. **Kept** once the checks have passed for three uninterrupted minutes and step 3 has happened, in either order. The trial then commits the boot (below), and the version is kept.

Until then the box runs on as it is, for as long as it takes: a quiet household isn't a reason to fall back. A restart before it is kept, by the owner or a power cut or a crash, falls back, so a new version whose network driver is dead costs the household at most its internet until someone restarts the box. There is no button that keeps a version early.

**Before Activate** nothing is routed by design, so step 3 is left out: a box upgraded during setup keeps the new version after its three healthy minutes. The trial tells the two apart by the HAL's firewall: before Activate the setup group is captive, and the HAL keeps its `captive` chain then and only then. (The core's API can't say: once the admin password exists, reading setup takes a session.)

**A hang** needs a power cycle, which falls back, until the hardware watchdog is on ([#304](https://github.com/aquamoth/wrenway/issues/304), on hold).

The trial is `wrenway-trial.service`: a long-running service (`Type=exec`), not a oneshot with a job timeout, so `multi-user.target` doesn't wait on it, with the 5-minute startup deadline inside it, and its last step the platform's commit (`wrenway-upgrade commit`). The counter of step 3 is the first rule of the HAL's `forward` chain: packets in from the WAN port in a connection's reply direction.

## Slots, configuration and the upgrade record

- **Two slots, one generation back.** The box runs from one slot; an upgrade writes the other, which held the version before. That version, and going back to it, stays until the next upgrade starts writing over it.
- **Each slot keeps its own configuration** (#310): slot A's core state in `/var/lib/private/wrenway`, slot B's in `wrenway-b`; the journal and the DHCP leases are shared. An upgrade's trial copies the running slot's state into the new slot's before the new core starts (`wrenway-copy-state.service`), so a fallback finds the old configuration untouched. Going back copies nothing: the slot it goes back to starts from its own state, as it was. After a factory reset, which removes the other slot's state, going back starts that version at first boot.
- **The upgrade record** is the one thing both slots share about upgrades, in `/var/lib/wrenway-upgrade/`, outside both slots' state, since a fallback brings back the old slot's whole store. `wrenway-upgrade` writes it; `wrenway-copy-state` reads whether the trial is going back. It holds:
  - the trial under way, if any: which slot, which version, and whether it is an upgrade or going back (which decides whether its state is copied);
  - each slot's version and what it is: running, on trial, previous (the box may go back to it), failed (it fell back from it), went back from, or empty;
  - the versions the box fell back from or went back from, which automatic updates skip. The record states facts; the rule is the core's;
  - the version that fell back in a quiet night, once.

  At each boot `wrenway-upgrade boot` (before the core) compares the record with how the box booted: the slot on trial is running and committed, so it is kept and the other becomes previous; or the box booted the other slot, so the trial fell back, that slot is failed and its version joins the withheld ones. It leaves the slots in `/run/wrenway-upgrade/`, where the HAL reads them for the core, which shows them. Each slot's version is its `/usr` partition's label (`wrenway_1.2.0`).

## The upgrade file

**The upgrade file is the image.** One file per platform and version, `wrenway-<version>-<platform>.img.zst` (`-debug` before the extension for the debug profile): the disk image, compressed with Zstandard, which the owner flashes to install a box and copies onto a stick to upgrade one. (Format 2 was a tar archive of the image's parts beside it, `.wwupdate`; it is gone, since a second download of the same parts cost more than the image's own.) The box reads it as a stream, unpacking it as it reads, so it needs no room to unpack it:

1. **The manifest's archive**, 64 KiB into the image: between the GPT's partition entries, which end at 17 KiB, and the first partition, at 1 MiB, where nothing else is. A tar archive (ustar) of three members:
   - `manifest.json`: the format (3), the platform (`x86-64`, `rpi5`), the profile (shipped or debug), the version, the slot's `usrhash`, the layout it needs (the card's or disk's layout version, 1 for the Pi's below), and each payload: where it goes, where it lies in the image and its size, its SHA-256, and for `/usr` and its hashes the partition UUID and label to give them.
   - `manifest.sig`: an Ed25519 signature of `manifest.json`'s bytes, made and checked with `ring`, which the HAL already uses.
   - `signers.md`: the signers file the build carried (below), or empty. It isn't in the manifest: only the root's own signature vouches for it.
2. **The payloads**, ranges of the image's bytes, in the image's order, after the first mebibyte. On the Pi: boot A (the boot partition, without the zeros at its end), slot A's verity hashes (without the zeros after the hash tree) and `/usr`. On x86: the unified kernel image, the one file in the EFI system partition's `EFI/Linux/`, whose clusters lie in one run, then `/usr` and its verity hashes.

Zstandard, at level 19: the image comes out as small as xz makes it, and unpacks some twenty times faster, in a few MiB of memory. Raspberry Pi Imager and Rufus write `.img.zst` as they come.

**Keys** (settled on [Map: lasting trust in Wrenway firmware releases](https://github.com/aquamoth/wrenway/issues/324)). An offline **root**, which the maintainer holds, signs the **signers file**, `signers.md`: a table of events, newest first, whose oldest row is the root and whose `signer` rows name the release keys official files are signed with, the root's signature its last line (`crates/upgrade-file/src/signers.rs`). Every image carries it in `/usr/lib/wrenway/signers.md`, and every upgrade file carries it. A box checks a file against the newer of its own image's signers file and the one the file carries, if the same root signed it and its rows extend the image's; it saves nothing, so a slot can't break the other, and a box learns a change by running a release that carries it. Rows it doesn't know (revoked, genuine, withdrawn, later) it reads past: each is built by the release that first needs it. Nothing expires, so the clock doesn't matter. A development image also carries the development key's public half in `/usr/lib/wrenway/upgrade-keys/`, the key committed in the repository; an official image never does. The keys: [`development/release.md`](../development/release.md).

**What the box refuses, before it writes anything:** a file not signed by a key it carries, for another platform, of another profile (as #310), needing another layout, older than the running version, the same build as the running slot, or too big for the slot; and any upgrade while a trial runs. Another build of the same version is taken, as on x86 now.

`cargo xtask image` puts the signed manifest into the image, then compresses it into the upgrade file, beside it.

## The steps, on any platform

1. **Find.** A udev rule restarts `wrenway-upgrade-scan.service` whenever a FAT file system on a USB disk comes or goes (and it runs at boot): it lists each `*.img.zst` at the top with mtools, in its sandboxed process, so the kernel never mounts a stick's file system, and reads each file's manifest and signature, unpacking only the image's first mebibyte. The HAL reports each file to the core, as taken or with why not, dropping those on a stick pulled out since.
2. **Stage.** On the owner's **Upgrade to …** (root account only), or at night, the HAL starts `wrenway-upgrade.service` with the file's id, or the path of the one the core fetched, and follows how much it has written. The program streams the file off the stick with mtools again, or from `/var`, checks it again, marks the other slot as being written in the record, makes it unbootable first (no boot entry or boot partition may name a half-written slot), then writes each payload, in the image's order, hashing as it writes, synced every 8 MiB, and reading it back past the page cache (the percent counts both, so it follows the disk, not the page cache), sets the partition UUIDs and labels (`sgdisk`, in the disk's table; the kernel's view stays until the restart), and makes the boot part bootable last: a boot partition's first block, held back while the rest was written, or the kernel image's name in the EFI system partition, written under one that can't boot. Any mismatch stops it with the slot left unbootable and the running slot as it was.
3. **Try.** It records the trial (slot, version, upgrade) and restarts the box into one trial boot of the other slot.
4. **Trial**, above, and the commit.

**Going back** is steps 3 and 4 alone, into the previous slot, recorded as going back: the same trial, so a previous version that no longer works with the box falls back to the newer one. On trial, **Go back** is a plain restart. The version gone back from is withheld at once.

## On the Raspberry Pi 5: tryboot

The Pi 5's firmware, in its EEPROM, does A/B itself ([`autoboot.txt`](https://www.raspberrypi.com/documentation/computers/config_txt.html#autoboot-txt)): `autoboot.txt` on the card's first partition names the boot partition to start, and another for a trial boot, which the running system asks for once by restarting with `reboot '0 tryboot'` (`systemctl reboot --reboot-argument='0 tryboot'`; systemd 257 takes no positional argument). The firmware clears the request before it starts, so any restart after it boots the normal partition again; a trial ends in a fallback unless the system writes the new partition into `autoboot.txt`. With `tryboot_a_b=1` the trial partition's own `config.txt` is read. The booted system reads in its device tree whether this is a trial boot (`/proc/device-tree/chosen/bootloader/tryboot`) and which partition it came from (`…/partition`), each a 32-bit big-endian number. Raspberry Pi's kernel carries the reboot argument to the firmware; Debian's doesn't (ADR 0013).

### The card's layout

Written once, by flashing the image; an existing card is flashed again, settings and all (the owner, #315). The image holds partitions 1 to 5; the first boot (`wrenway-card`, as now) grows 5 and makes 6 to 8.

| # | Partition | Size | What it is |
| --- | --- | --- | --- |
| 1 | selector | 8 MiB | FAT, only `autoboot.txt` |
| 2 | boot A | 256 MiB | FAT: `config.txt`, `cmdline.txt` (with slot A's `usrhash`), `kernel8.img`, `initramfs8`, the device trees and overlays, as the one boot partition has them now |
| 3 | boot B | 256 MiB | the same for slot B; empty FAT as flashed |
| 4 | slot A's verity hashes | 64 MiB | reserved at full size in the image |
| 5 | slot A's `/usr` | 2 GiB | minimized in the image, last in it, so the first boot grows the partition to full size; the file system and its hashes stay as they are |
| 6 | slot B's verity hashes | 64 MiB | made at first boot |
| 7 | slot B's `/usr` | 2 GiB | made at first boot, `_empty` |
| 8 | `/var` | 512 MiB to 16 GiB | made at first boot |

The three FAT partitions are of the EFI system partition's type, as the one boot partition is now, labelled `wrenway-select`, `wrenway-boot-a` and `wrenway-boot-b`. A slot is its boot partition and its two `/usr` partitions, by position: slot A is 2, 4 and 5, slot B is 3, 6 and 7, as the x86 disk's slots are positions too. The image is about 1 GiB with slot A minimized, and the card needs 8 GB; the minimum card size is settled at the end, with the slots' sizes (blueprint).

`autoboot.txt` as flashed:

```
[all]
tryboot_a_b=1
boot_partition=2
[tryboot]
boot_partition=3
```

### What changes on the box

- **`wrenway-var-generator`** reads the slot from the `/usr` partition's position (5: A, 7: B) on the card as on the disk, and from then on treats the card as it treats an installed x86 disk: slot B's core uses `wrenway-b`, and the factory reset removes the other slot's state. A trial boot is the device tree's `tryboot` = 1, in place of x86's `LoaderBootCountPath`: it starts `wrenway-copy-state.service` (for an upgrade, by the record) and `wrenway-trial.service`. It mounts the booted slot's boot partition (`wrenway-boot-a` or `-b`) at `/boot`, in place of the one labelled `esp`; the commit checks that it is the device tree's `partition`.
- **The commit** rewrites `autoboot.txt` with the two numbers swapped, in place of x86's `systemd-bless-boot good`: `[all]` names the slot just kept, `[tryboot]` the other. The file has a fixed length, so the commit writes its one sector in place, on the partition's device, after checking that the sector holds the file as it was, and reads it back. The selector is written by nothing else, and is never mounted. A power cut during that one write is the one moment a card can be left needing a computer: `autoboot.txt` is a text file of five lines anyone can put right on another computer, and the last resort stays flashing the card again (#276).
- **Staging** writes the other slot's partitions on the card's own devices while the box runs, each opened exclusively, so the kernel refuses one anything has open: `/usr` and its hashes, and boot A's partition onto the other boot partition, its first block last. That partition is zeroed whole before anything else is written, so the firmware finds nothing there to start while the slot is half written; the boot partition's first block is written after the rest of the slot. The writing is `wrenway-upgrade.service`'s, the HAL's own unit (ADR 0002), as the install's is; the HAL's sandbox stays as it is.
- **Requesting the trial** is `systemctl reboot --reboot-argument='0 tryboot'`; going back on a trial is `systemctl reboot`.

## On x86

The same file, staged while the box runs, in place of booting the stick (#310), which still needs the firmware's boot menu. #310's staging carries over: it writes the other slot's partitions and publishes the kernel image in the EFI system partition under a name with one boot attempt (`+1`), and the trial blesses it (`systemd-bless-boot good`). What changes is where it reads from (the file's payloads, not the stick's partitions), that it writes partitions of a disk in use (the other slot's, which nothing has open, and the mounted EFI system partition through its file system), the trial's end and step 3, and going back, which publishes the previous slot's image again as a new generation with one boot attempt. systemd-boot sorts entries by their version before their names, so an older version would never be tried, nor kept: the slot on trial is started once by `LoaderEntryOneShot`, and the commit makes it `LoaderEntryDefault`, each a pattern naming its usrhash. "Upgrade existing installation" on the install stick is gone.

## On other hardware

Every platform that can hold two versions and fall back gets these steps, through its own boot's way of trying a version once where it has one, and through Wrenway's own (systemd-boot's boot counting is today's) where it hasn't. A platform that can't hold two is supported with that limit said plainly. Each platform's HAL owns the steps that differ: writing the slot, asking for the trial, telling a trial boot, and the commit.

## Testing

- **Unit tests**: the manifest and signature checks and every refusal (`crates/upgrade-file/`), the record's transitions (kept, fell back, gone back, a restart during each), the staging plan's checks, the selector's two contents and finding it in a FAT, and reading the device tree's numbers (`crates/debian-hal/src/firmware.rs`).
- **The hands-on lab plays tryboot** as it plays the firmware now (`xtask/src/lab/pi.rs`): it reads `autoboot.txt` from partition 1, takes the boot partition it names, and adds `chosen/bootloader/tryboot` and `partition` to the device tree it hands QEMU. QEMU runs with `-no-reboot`, and the lab starts it again on each restart, as a firmware reads the card again; a restart whose console shows the kernel's `reboot: Restarting system with command '0 tryboot'` makes the next start, only the next, a trial.
- **`cargo xtask upgrade-test`** upgrades from files on USB sticks, through the API: a broken version falls back, a good one is kept, going back returns the old configuration, and a restart during a trial falls back. The box isn't activated there, so its trials pass on health alone. `--pi` runs it on the emulated Pi 5, the test playing tryboot as the lab does.
- **The hands-on lab** shows step 3: an activated box on trial waits for a routed connection, and keeps the version once a LAN client's connection through it is answered.
- **On the board**: the firmware's real `tryboot` and `autoboot.txt`, an upgrade kept, one that falls back, a power cut during a trial, and going back, which emulation can't prove.

## Built in #315

The slices below were built together, in one branch.


1. The card's new layout, flashed once: the selector and two boot partitions, slot A grown at first boot, slot B and per-slot state on the card, `/boot` from the device tree; the lab reads `autoboot.txt`.
2. The upgrade file: format, signing with the development key, written by `cargo xtask image` for both platforms.
3. The trial's new rules: no end, the startup deadline, forwarded traffic (the HAL's counter), health alone before Activate; on x86 first, where it exists.
4. Upgrading from a stick on the Pi: finding files, staging the other slot, the record, the trial boot and its commit; the lab's tryboot; the upgrade test under emulation.
5. The Settings tab's firmware row and its API: files found, upgrade, progress, trial, fell back.
6. Going back, on both platforms.
7. The x86 upgrade from a file while running; the stick's "Upgrade existing installation" goes.
8. The hand checks on the board.
