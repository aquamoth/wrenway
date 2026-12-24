# Upgrades are signed files, tried once by the platform's own boot

A new system version reaches a box as one signed file per platform, `wrenway-<version>-<platform>.img.zst` (the image itself, since format 3: the file that installs a box upgrades one), from a USB stick first, later from a browser upload and from the official release location. The running box writes it into its other slot and restarts into it once, through the platform's own way of trying a boot: systemd-boot's boot counting on x86, the firmware's `tryboot` with `autoboot.txt` on the Raspberry Pi 5, and Wrenway's own where a platform has none. The new version is kept once it has been healthy for three minutes and has forwarded traffic between the LAN side and the WAN both ways; any failed check, and any restart before then, falls back to the previous version with the configuration it had. The owner can go back one version at any time until the next upgrade. How: [`docs/design/upgrades.md`](../design/upgrades.md), settled in [#315](https://github.com/aquamoth/wrenway/issues/315).

## Decision

- **One file for every way in.** A USB stick, an upload and a download all hand the HAL the same file, which it checks before writing anything: an Ed25519 signature over a manifest that names the platform, profile, version, layout and every payload's SHA-256.
- **The box stages itself while it runs.** Nothing is booted from the stick (#310 needed the firmware's boot menu for that), and the stick needs no flashing.
- **The platform's own boot tries the version once.** A trial boot that isn't committed is forgotten by the boot itself, so a restart for any reason falls back, even when the new version never ran far enough to say so.
- **Kept on proof that the box routes, never by a button.** Three healthy minutes alone don't prove the network drivers work, and a fixed deadline would throw away a good version in a quiet household. So the trial waits for one forwarded connection with traffic both ways, however long that takes, and a restart meanwhile falls back. Before Activate nothing is routed, so health alone keeps it.
- **On the Pi, `autoboot.txt` on a partition of its own picks one of two boot partitions,** one per slot. The selector is written only at a commit, one sector in place.
- **The Pi's card is flashed once more** for this layout: two full-size slots, each with its own boot partition. No migration from today's card.

## Considered options

- **systemd-sysupdate**, as ADR 0001 planned: it can't drive the Pi's `tryboot` or check our manifest, it takes directories or URLs and not one file, and #310 already does its staging itself in the HAL. Not taken.
- **RAUC or SWUpdate:** mature bundles and A/B on many boards, but a second update system beside systemd's boot counting and our HAL's staging, for two platforms we already handle.
- **One boot partition on the Pi, with each slot's files in a directory (`os_prefix=`) and `tryboot.txt`:** fewer partitions, but writing slot B's kernel then risks the file system slot A boots from, and a commit still rewrites a file.
- **Booting the stick to upgrade, as #310 does:** needs the boot menu on x86 and a flashed stick, and the Pi can't choose a USB boot by itself without changing its EEPROM's boot order.
- **Keeping the version after its health alone, or after a deadline:** misses a dead network driver, which only forwarding traffic shows.
- **A power-cycle gesture to go back after a version was kept** (ADR 0001): a kept version has routed traffic, so its management worked; going back is in the web UI, and a box that can't be reached is the recovery's (#276), and its card's or disk's last resort.

## Consequences

- The HAL keeps one thing across boots: the upgrade record, beside both slots' state, since a fallback brings back the old slot's store. It reports what each slot holds; the core decides what to show, and what automatic updates skip.
- The HAL's sandbox gains write access to its own disk's boot and other-slot partitions (ADR 0002).
- A release needs a signing key and someone who holds it, settled with release metadata (map 4); until then builds are signed with a development key.
- A Pi card flashed before this must be flashed again, settings included.
- The upgrade test needs a box with an upstream and a LAN client.
