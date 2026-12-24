# Debian 13 A/B images for the first platform

The first platform, a two-NIC x86 box of Intel NUC class, runs a custom image built with mkosi from Debian 13 (trixie) packages. Updates write a whole image into the second of two read-only system partitions. dm-verity checks the partitions, systemd-sysupdate installs updates, and systemd-boot counts boot attempts. We chose Debian for free, long security support of every daemon we drive, the absence of a single controlling company, a small footprint, and mature tooling for exactly this image pattern (systemd's ParticleOS builds Debian 13 the same way). Other platforms may run other operating systems behind their own platform adapters. This decision covers only the first platform.

## Considered options

- **FreeBSD** (as OPNsense and pfSense use): better built-in rollback (boot environments) and fresher ports. Rejected because of a smaller community (the reason OPNsense and others gave for leaving BSD forks), no Microsoft-signed shim for Secure Boot, Rust a tier below Linux, and no access-point Wi-Fi, simulated Wi-Fi or Raspberry Pi 5 for later platforms. It may suit a later wired-only platform.
- **CentOS Stream 10 bootc:** ready-made image updates, but it previews RHEL rather than being a stable release. Its base image is about 0.9 GB, its automatic rollback is young, it was slower to ship the Unbound 1.26.2 fixes, and `mac80211_hwsim` (needed by the VM lab) isn't in its public repos. AlmaLinux and Rocky Linux 10 support longer (to 2035) but share the image size and kernel packaging.
- **Ubuntu Server 26.04:** close to Debian, but `unbound`, `dnsmasq`, `hostapd` and `lldpd` are in universe, which is officially community-supported unless each machine is attached to Ubuntu Pro. The Unbound 1.26.2 CVEs were still untriaged there two weeks after release, against two days in Debian.
- **Fedora:** about 13 months of support per release is too short for an unattended appliance.
- **Alpine:** no systemd, so no sysupdate, boot counting or service sandboxing.
- **Buildroot or Yocto:** we would become the distribution and own every CVE. Buildroot has no Kea package.
- **NixOS:** releases last 7 months, and it renders configuration at build time while our platform adapter does it at run time.
- **A copy-on-write root (btrfs or ZFS snapshots) with in-place package upgrades:** smaller downloads, but every box drifts from the tested image, verity is impractical, and both versions share one filesystem. Copy-on-write stays possible for the data partition.
- **RAUC instead of systemd-sysupdate:** more mature, but a second bundle and bootloader system next to systemd. It is the fallback if sysupdate, still labelled experimental, changes under us.

## Consequences

- Packages come from Debian stable first, then trixie-backports per package (Kea 3.0, for example). A short, justified list of packages is rebuilt in our own repository when Debian is slow with a fix or a feature needs a newer version. Each rebuilt package is a patch duty we own.
- The image holds no state. Each slot keeps its own copy of the configuration: an update copies the current configuration into the new slot and converts it there, and daemon configs are generated at boot.
- A new image boots on trial. It is kept once it is healthy: the core runs, the firewall is loaded, it stays up for three minutes, devices reconnect and traffic flows, and the internet is reachable if it was before the update. An owner login confirms it early. Otherwise the appliance falls back, the owner may try again or discard the update, and automatic updates skip that version.
- After an update is kept, the owner can still return to the previous image: from the web UI, from the boot menu, or by a power-cycle gesture. Each boots the previous image once without changing the default.
- OS packages can't be added at run time, so plugins must ship some other way.

_Note, 2026-11-11:_ plugins now ship their OS components as signed system extensions in a writable plugin area, installed by the HAL ([ADR 0002](0002-only-the-hal-is-privileged.md), [`docs/design/hal.md`](../design/hal.md)). What this ADR calls a platform adapter is now the HAL.

_Note, 2026-12-23:_ not system extensions but a root folder of its own for each plugin: [ADR 0017](0017-a-plugin-runs-in-a-root-folder-of-its-own.md).

- Platforms that can't hold two images may go without A/B.

_Note, 2026-12-01:_ the image is now the install stick ([#120](https://github.com/aquamoth/wrenway/issues/120)): it holds the EFI system partition and slot A only, minimized, to fit a 1 GB stick, and runs live from it. The installer writes this layout, at full size, onto the box's disk ([#121](https://github.com/aquamoth/wrenway/issues/121)). Whether a box is live or installed is decided at boot: `/var` comes from the disk `/usr` came from, or from memory when that disk has none.

_Note, 2026-12-20:_ how updates arrive, how a new image is kept, and going back to the previous one are now [ADR 0014](0014-upgrades-are-signed-files-tried-once-by-the-platforms-own-boot.md)'s ([#315](https://github.com/aquamoth/wrenway/issues/315)): a signed upgrade file the running box writes into its other slot, not systemd-sysupdate; kept once it has been healthy for three minutes and has forwarded traffic between the LAN side and the WAN, with no owner login to keep it early and no internet check; going back from the web UI, tried as an upgrade is, with no power-cycle gesture.
