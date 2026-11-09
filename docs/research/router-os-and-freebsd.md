# Router operating systems, and FreeBSD as a base

Research date: 2026-11-09. Ticket: #24.

The questions: what do existing router and firewall systems run on, and why? And is FreeBSD a better base for the first platform (a two-NIC x86 box, Intel NUC class, Intel i225/i226 NICs) than the Linux shortlist in [Base OS candidates][base-os] (ticket #11)? The architecture lets each platform run its own OS behind its own platform adapter, so this is only about the **first** platform.

How to read this:

- Claims link to primary sources: project docs, release notes, man pages, source trees, package repositories and security advisories.
- **[unverified]** means no primary source was found.
- **[tested]** means it was run on the same Linux x86-64 workstation as the earlier boot tests (KVM, QEMU 8.2.2) on 2026-11-09, or read straight out of a package repository or source tree. Method and numbers are in [Boot tests](#boot-tests-tested).
- **[inference]** marks a conclusion drawn from source code or docs that no source states outright.
- **[subjective]** marks a judgement.
- Some lessons come from an earlier private project that ran OPNsense in a lab. They are in [Lessons from an earlier OPNsense lab](#lessons-from-an-earlier-opnsense-lab).

## TL;DR

- **FreeBSD should not displace Debian 13 + mkosi for the first platform.** It wins on packages and on built-in rollback. It loses on Wi-Fi, which the appliance's own design leans on, and on Secure Boot, the Raspberry Pi 5 and simulated Wi-Fi in the VM lab. Reasons are in [Verdict](#verdict).
- **Prior art splits cleanly.** Every system here that ships Wi-Fi runs Linux: OpenWrt, Turris OS and GL.iNet (OpenWrt), UniFi OS (Debian), MikroTik RouterOS, Firewalla. FreeBSD appears only in wired firewall distributions, OPNsense and pfSense. Both of them advise external access points for 802.11ac and newer ([OPNsense wireless][opn-wifi], [Netgate][pf-ap]).
- **Vendors that left FreeBSD said why.** OPNsense dropped HardenedBSD for plain FreeBSD in 2021 because "most of the surrounding world … aim[s] for FreeBSD" and a small upstream team caught too few problems ([announcement][opn-hbsd]). Juniper's Linux-based Junos OS Evolved says Linux "leverages a much wider, dynamic, and active development community" than classic Junos on FreeBSD ([Juniper][junos-evo]). Netgate, which makes the FreeBSD-based pfSense, built its fast router TNSR on Ubuntu with VPP ([TNSR][tnsr]).
- **FreeBSD can't be the per-device-key access point.**
  - The drivers for modern Intel, Realtek, MediaTek and Qualcomm 802.11ac/ax chips run through LinuxKPI, which supports station mode only ([linuxkpi_wlan(4)][man-lkpi]).
  - Host AP mode is left to older native drivers: ath(4) at 802.11n, and Realtek USB rtwn(4) ([ath(4)][man-ath], [rtwn(4)][man-rtwn]).
  - hostapd's BSD driver has no `set_sta_vlan` or `if_add`, so VLAN by key or by RADIUS can't work, in the base system or in ports **[inference from source]** ([driver_bsd.c][src-driver-bsd]).
  - That rules out the design from ticket #22 (one network name, per-device keys, each key a VLAN) on the appliance itself.
- **No simulated Wi-Fi for 15.x in the VM lab.** wtap(4), FreeBSD's counterpart to mac80211_hwsim, gained host AP and WPA support only on `main` (16-CURRENT) on 2026-06-16. stable/15 still has mesh and ad-hoc only ([commit][wtap-commit], [stable/15 source][wtap-15]).
- **No Raspberry Pi 5.** The 15.1 RPI image carries device trees up to the Pi 4 and CM4 only ([RPI.conf][rpi-conf]). The source tree has imported Pi 5 device-tree files but no BCM2712 or RP1 drivers **[tested]** (code search, 2026-11-09).
- **Rollback is better than Debian's out of the box.**
  - ZFS boot environments are standard. `bectl activate -t` boots a new environment once. If that boot fails, the loader falls back to the previous one ([bectl(8)][man-bectl], [zfsbootcfg(8)][man-zfsbootcfg]).
  - pkgbase (base system as packages) is the default in 15.1. Each release publishes a full base repository tarball, which suits offline updates ([15.1 notes][rn-151], [15.1 announcement][ann-151]).
  - On Debian the equivalent pieces, systemd-sysupdate and boot counting, are ours to assemble, and sysupdate is "experimental" ([base OS research][base-os]).
- **Packages are fresher than Debian's.** FreeBSD 15's quarterly packages have:
  - Kea 3.2.1, hostapd 2.12, FreeRADIUS 3.2.10, chrony 4.9 and wireguard-tools 1.0.20260223;
  - Unbound 1.26.2, a day after upstream.

  Debian 13 has Kea 2.6.3, hostapd 2.10, FreeRADIUS 3.2.7, chrony 4.6.1 and wireguard-tools 1.0.20210914 **[tested]** ([pkg repo][pkg-repo]; Debian from [base OS research][base-os]).
- **The base system's own Unbound lags badly.** `local_unbound` in 15.1-RELEASE-p6 has had no fix since May. The July, September and October Unbound advisories (17 CVEs in VuXML) are unpatched there ([releng/15.1 history][unbound-releng], [VuXML][vuxml]). The ports Unbound is current, so the appliance would use that **[subjective]**.
- **Secure Boot is weak.** There is no Microsoft-signed shim for FreeBSD. The route is to self-sign with uefisign(8) and enrol your own keys. The Foundation's guide says the loader doesn't verify the kernel ([Foundation][fbsd-sb]). freebsd-update doesn't update the EFI loader yet ([D58990][d58990]). Debian ships a Microsoft-signed shim ([Debian][deb-sb]).
- **Support per release is shorter than Debian's; per branch it is similar.** 15.1 ends 2027-03-31, three months after the next minor release. stable/15 is supported to 2029-12-31 ([FreeBSD security][fbsd-sec]). Debian 13 has security support to 2028 and LTS to 2030.
- **Boot and footprint are close to Debian.** The FreeBSD 15.1 ZFS VM image reached login in 6.4 s once the loader's 10 s countdown was skipped. It used about 160–220 MiB **[tested]**. OPNsense 26.7 nano took 33.3 s, including about 17 s of deliberate waits, and used about 450 MiB **[tested]**.
- **Rust is fine.** `x86_64-unknown-freebsd` and `aarch64-unknown-freebsd` are Tier 2 with host tools ([Rust platform support][rust-tiers]). Linux x86-64 is Tier 1.

## Prior art: what router systems run on

| System | Base OS | How it updates | Reason for the base, where a primary source gives one |
|---|---|---|---|
| **OpenWrt** | Its own Linux distribution: "a Linux operating system targeting embedded devices" ([README][owrt-readme]) | sysupgrade: wipe, install, restore saved config ([base OS research][base-os]) | None found in a reachable primary source; openwrt.org blocks automated fetches **[unverified]** |
| **Turris OS** | OpenWrt. Each major version follows one OpenWrt release; 9.x is OpenWrt 24.10 ([versions][turris-ver]) | Btrfs snapshot before and after each update, plus a weekly one; roll back from the web UI or `schnapps` ([schnapps][turris-schnapps]) | — |
| **GL.iNet** | OpenWrt; the docs link to a GL.iNet OpenWrt tree as the source code ([docs][glinet]) | — | — |
| **OPNsense 26.7** | FreeBSD 15.1 ([26.7 notes][opn-267]). HardenedBSD patches on FreeBSD from 2016 to 21.7; plain FreeBSD again since 22.1 ([16.1 notes][opn-161], [announcement][opn-hbsd]) | Kernel and base as signed binary sets, packages via pkg; minor updates about every two weeks; ZFS snapshots for rollback (see below) | Forked from pfSense in 2014 over code quality, security separation, closed build tools and licensing ([fork][opn-fork]). Left HardenedBSD for "great interoperability with FreeBSD since that is where the general developer community is focused" ([announcement][opn-hbsd]) |
| **pfSense CE 2.9.0 / Plus 26.07** | FreeBSD 16.0-CURRENT snapshots ([versions][pf-versions]) | CE: in place. Plus: upgrade inside a new ZFS boot environment, automatic rollback since 24.03 ([boot environments][pf-be]) | None found **[unverified]** |
| **VyOS 1.4 / 1.5** | Debian 12. Forked from Vyatta, which was "based on Debian GNU/Linux" ([history][vyos-hist]) | — | Inherited from Vyatta |
| **IPFire** | Its own Linux "built from source for a single purpose: to be a firewall and nothing else" ([about][ipfire]) | Core Updates | Firewalls of the time "were either expensive, closed, or both" ([about][ipfire]) |
| **UniFi OS (Dream Machines, Cloud Gateways)** | Debian. UniFi OS 6.0.17 (2026-11-05) "Upgraded the Debian distribution to Trixie" ([release feed][unifi-rss]); the earlier Debian version **[unverified]** | Vendor firmware | — |
| **MikroTik RouterOS** | Linux kernel: 3.3.5 in v6, 5.6.3 in v7 ([specifications][mt-spec]) | Vendor packages | — |
| **Firewalla** | Linux. The Gold platform directory holds kernel modules for Ubuntu-style kernels (`5.15.0-27-generic`, `6.5.0-25-generic`) and a `bionic` tools directory, which points to Ubuntu **[inference]** ([source tree][fw-gold]) | — | — |
| **Juniper Junos OS / Junos OS Evolved** | Classic Junos on FreeBSD; Evolved on "a native Linux system" ([Juniper][junos-evo]) | — | "Having Linux as a base leverages a much wider, dynamic, and active development community" ([Juniper][junos-evo]) |
| **Netgate TNSR** | Ubuntu with VPP and DPDK ([TNSR][tnsr]) | — | Netgate's high-speed product, from the maker of the FreeBSD-based pfSense |

What the pattern says **[subjective]**:

- Every product here that serves Wi-Fi itself runs Linux.
- FreeBSD survives where the box is a wired firewall with a web UI, and the access points are someone else's.
  - OPNsense: "most companies use separate access points … nowadays most devices expect wireless-ac, which isn't supported" ([wireless][opn-wifi]).
  - Netgate: "the best practice is Using External Wireless Access Points, especially if clients require 802.11ac or newer standards" ([suitability][pf-ap]).
- Two vendors gave reasons for leaving or avoiding FreeBSD forks or FreeBSD itself, and both were about community size: OPNsense leaving HardenedBSD, and Juniper moving to Linux.

### How OPNsense and pfSense ship updates and roll back

**OPNsense:**

- **Cadence:** two major releases a year, minor updates about every two weeks ([updates][opn-updates]).
- **Mechanism:** `opnsense-update` installs "combined kernel and base system upgrades using remotely fetched binary sets, as well as package upgrades via pkg". `-l` points it at a local directory of sets instead ([opnsense-update(8)][opn-update-man]).
- **Not pkgbase:** OPNsense doesn't use FreeBSD's pkgbase. 26.7.4 says "disable FreeBSD-base repository" ([26.7 notes][opn-267]).
- **Major upgrades are "installed offline"** across reboots, with no web or SSH server running. "If something fails, you will need a secondary connection or direct access to revert to a snapshot" ([updates][opn-updates]).
- **Packages:** `opnsense-revert` reinstalls earlier package versions "as long as the selected mirror caches said release" ([opnsense-revert(8)][opn-revert-man]).
- **System rollback:** ZFS snapshots under System ‣ Snapshots, chosen from the boot menu. They need ZFS; UFS installs can't use them. The documented workflow is manual: make a `known-good` snapshot, change things, then roll back by hand ([snapshots][opn-snap]).
- **No automatic snapshot.** In the earlier private project's lab, OPNsense 26.7.8's scheduled "automatic firmware update" installed minor updates only and took no snapshot first.
- **The boot loader isn't updated in place.** 26.7's notes say a microcode-loading fix in the FreeBSD 15.1 loader "can only be reached by reinstall or manually updating the boot code" ([26.7 notes][opn-267]).

**pfSense:**

- **Boot environments are Plus only.** ZFS boot environments are "available only in pfSense Plus software version 22.05 and later. They are not available on pfSense CE software" ([boot environments][pf-be]).
- **Plus 24.03 and later** create a new boot environment, upgrade inside it, check the result, reboot into it, and can "automatically roll back" on boot errors ([how it works][pf-be-how]).
- **CE releases are rare.** 2.8.0 (2025-05), 2.8.1 (2025-09), 2.9.0 (2026-08) ([versions][pf-versions]). CE 2.9.0 ships Unbound 1.24.2 ([2.9.0 notes][pf-290]).
- **The fix path can't be traced.** The public pfSense ports tree was last updated on 2026-03-26 **[tested]** ([ports tree][pf-ports]).

## FreeBSD for the first platform

### Comparison table

Debian 13 is repeated from the [base OS research][base-os] for reference. OPNsense and pfSense are listed as "FreeBSD distributions" we could build on.

| Candidate | Updates and rollback | Read-only root | Footprint and boot | Init and Rust fit | Support per release | VM testing | Wi-Fi AP with per-station VLAN |
|---|---|---|---|---|---|---|---|
| **Debian 13 + mkosi** (reference) | Our own A/B images: mkosi + systemd-sysupdate (experimental) or RAUC | With mkosi `Verity=` | 3.6 s systemd boot, 211 MiB **[tested]** | systemd; rustc Tier 1 target | Security to 2028-08-09, LTS to 2030-06-30 | qcow2 images; `mkosi vm`; mac80211_hwsim | Yes: hostapd 2.10 with nl80211, `wpa_psk_file` `vlanid=` |
| **FreeBSD 15.1** | pkgbase (pkg for the base system) is the default; freebsd-update remains for distribution-set installs through stable/15 ([15.0 announcement][ann-150], [15.1 notes][rn-151]). ZFS boot environments with boot-once activation ([bectl(8)][man-bectl]) | NanoBSD: two code partitions and `/cfg`, read-only, `/etc` and `/var` in memory ([NanoBSD][nanobsd]); its update scripts flip the MBR active partition ([updatep1][nanobsd-updatep1]) | VM image download 635 MiB (ZFS qcow2.xz). 6.4 s to login (countdown skipped), ~160–220 MiB **[tested]** | rc.d, no systemd. Rust Tier 2 with host tools ([Rust][rust-tiers]) | 15.1 to 2027-03-31; stable/15 to 2029-12-31 ([security][fbsd-sec]) | virtio works **[tested]**. No hwsim; wtap host AP only on 16-CURRENT ([commit][wtap-commit]) | **No.** LinuxKPI drivers are station-only; hostapd's BSD driver has no per-station VLAN ([linuxkpi_wlan(4)][man-lkpi], [driver_bsd.c][src-driver-bsd]) |
| **OPNsense 26.7** (as a base) | Binary sets + pkg, in place; manual ZFS snapshots ([opnsense-update(8)][opn-update-man], [snapshots][opn-snap]) | Nano image: UFS root, `/var/log` and `/tmp` on tmpfs **[tested]** | Nano image 468 MiB bz2, 3 GiB raw. 33.3 s to login (BIOS), ~450 MiB **[tested]** | rc.d + configd + PHP. Our code would sit beside its config.xml **[subjective]** | Each major ~6 months, minors every two weeks ([updates][opn-updates]) | Nano image boots only with BIOS, not UEFI **[tested]** | Same as FreeBSD; OPNsense itself says 802.11ac "isn't supported" ([wireless][opn-wifi]) |
| **pfSense CE 2.9 / Plus** (as a base) | CE in place; Plus boot environments with auto-rollback ([boot environments][pf-be]) | — | Not measured | rc.d + PHP | CE about one release a year ([versions][pf-versions]) | Not tested | Same as FreeBSD; Netgate advises external APs ([suitability][pf-ap]) |

### Package versions

These are the versions on 2026-11-09. FreeBSD rows come from the official `FreeBSD:15:amd64` package repository, read directly **[tested]** ([pkg repo][pkg-repo]). The firewall column is pf in every FreeBSD row.

| Base | dnsmasq | Kea | Unbound | hostapd | wireguard-tools | FreeRADIUS | chrony | lldpd | net-snmp | iperf3 | rust |
|---|---|---|---|---|---|---|---|---|---|---|---|
| **Upstream** | 2.93 | 3.2.1 / 3.0.5 LTS | 1.26.2 | 2.12 | 1.0.20260223 | 3.2.10 | 4.9 | 1.0.23, 2026-10-25 ([releases][lldpd-rel]) | — | 3.22 ([release notes][iperf-rel]) | — |
| **FreeBSD 15 quarterly (2026Q4)** | 2.93 | 3.2.1 | 1.26.2 | 2.12 | 1.0.20260223 | 3.2.10 | 4.9 | 1.0.21 | 5.9.5.2 | 3.22 | 1.98.1 |
| **FreeBSD 15 latest** | 2.93 | 3.2.1 | 1.26.2 | 2.12 | 1.0.20260223 | 3.2.10 | 4.9 | 1.0.21 | 5.9.5.2 | 3.22 | 1.99.1 |
| **FreeBSD 15.1 base system** | — | — | 1.25.1 (`local_unbound`) ([source][unbound-releng]) | 2.11 ([version.h][src-hostapd-ver]) | `wg(8)` and `if_wg(4)` in base ([source][src-wg]) | — | — | — | bsnmpd ([15.0 notes][rn-150]) | — | — |
| **OPNsense 26.7 nano, as shipped** **[tested]** | 2.93 | 3.0.3 | 1.25.1 | 2.11 | — | plugin | — | — | — | plugin | — |
| **OPNsense 26.7.8** ([notes][opn-267]) | — | 3.0.4 (26.7.3) | 1.26.2 | 2.12 (26.7.2) | — | — | — | — | — | — | — |
| **pfSense CE 2.9.0** ([notes][pf-290]) | — | 3.0.2 | 1.24.2 | — | — | — | — | — | — | — | — |
| **Debian 13** ([base OS research][base-os]) | 2.91 + patches | 2.6.3; 3.0.3 in backports | 1.26.2 (security) | 2.10 | 1.0.20210914 | 3.2.7 | 4.6.1 | — | — | — | 1.85 |

### Patch cadence: one probe

This is the same probe as the [base OS research][base-os]: Unbound 1.26.2 of 2026-10-21, which fixed five CVEs ([release][unbound-rel]).

| Base | When the fix arrived |
|---|---|
| FreeBSD ports (`main` and `2026Q4`) | 2026-10-22, "Security update 1.26.1 => 1.26.2" in both ([main][ports-unbound], [2026Q4][ports-unbound-q4]). VuXML entry the same day as upstream ([VuXML][vuxml]). The quarterly package was 1.26.2 on 2026-11-09 **[tested]** |
| FreeBSD base, stable/15 | 2026-11-05, 15 days ([commits][unbound-stable15]) |
| FreeBSD base, releng/15.1 | **Not yet.** No commit to `contrib/unbound` since 2026-05-28, and no Unbound advisory after FreeBSD-SA-26:33 (2026-06-09) ([commits][unbound-releng], [advisories][fbsd-adv], [SA-26:33][sa-2633]). The July (1.25.2) and September (1.26.1) batches are missing too ([VuXML][vuxml]) |
| OPNsense 26.7.8 | 2026-10-30, 9 days ([notes][opn-267]) |
| pfSense CE 2.9.0 | Ships 1.24.2 ([notes][pf-290]). The public ports tree stops at 2026-03-26, so later fixes can't be traced **[unverified]** ([ports tree][pf-ports]) |
| For comparison | OpenWrt 1 day, Debian 2, NixOS 2, Fedora 5 ([base OS research][base-os]) |

Other signals:

- **dnsmasq:**
  - The six CVEs of May 2026 reached FreeBSD ports on 2026-05-11 as "2.92rel2 (6 CVEs)" ([commits][ports-dnsmasq]).
  - The four CVEs published on 2026-10-29 have no upstream fix. FreeBSD ports and VuXML have nothing yet either, the same as Debian ([CVE-2026-93007][cve-93007], [VuXML][vuxml]).
- **FreeBSD's own advisories are frequent.** There were 73 security advisories in 2026 up to 2026-10-14. Two were for pf: SA-26:09 ("pf silently ignores certain rules") and SA-26:14 (stack overflow with crafted SCTP) ([advisories][fbsd-adv], [15.1 notes][rn-151]).
- **`pkg audit` checks installed packages against VuXML** **[inference]**. This plays the role of Debian's security tracker.
- **The base/ports split matters.** Ports security fixes arrive fast, and quarterly branches get them the same day. Contributed software in the base system waits for an advisory, and `local_unbound` evidently waited months **[subjective]**.

### FreeBSD 15.x in detail

**Release and support:**

- 15.0 came out on 2025-12-02; 15.1 is the current production release (2026-06-16). 15.2 and 14.6 are upcoming ([releases][fbsd-rel]).
- "Each minor release is only supported for three months after the next minor release." From FreeBSD 15 on, "each stable branch is explicitly supported for 4 years from its dot-zero release" ([security][fbsd-sec]).
- In practice: a minor upgrade about every six months, inside a branch supported to 2029-12-31 **[subjective]**.

**Updates and rollback:**

- **pkgbase:** the base system as packages. It was a "technology preview" in 15.0 ([15.0 announcement][ann-150]). In 15.1 the installer uses it by default, and VM and cloud images ship with pkg and update base packages on first boot ([15.1 notes][rn-151]). The 15.1 VM image had 500 base packages installed **[tested]**.
- **Distribution sets and freebsd-update** remain "for the lifetime of the FreeBSD 15 stable branch", with removal planned for 16 ([15.0 announcement][ann-150]). freebsd-update "requires that the host being upgraded have Internet connectivity" ([15.0 notes][rn-150]).
- **Offline updates:** each release publishes a `pkgbase-repo.tar` per architecture ([15.1 announcement][ann-151]). freebsd-base(7) documents a local `file://` repository and installing into an alternate root with `pkg -r` ([freebsd-base(7)][man-freebsd-base]). Together these allow updates from a USB stick or a LAN peer **[inference]**.
- **Boot environments:**
  - `bectl activate -t` makes a boot environment active "only for the next boot" ([bectl(8)][man-bectl]).
  - The loader's one-time setting is deleted when read: "If booting fails, the machine automatically reverts to the previous boot configuration" ([zfsbootcfg(8)][man-zfsbootcfg]).
  - 15.1 adds `bectl create -E` for an empty environment ([15.1 notes][rn-151]).
- **A/B from parts that ship today** **[subjective]**: create a boot environment, update it with `pkg -r` from the local repository, `bectl activate -t`, reboot, run health checks, then `bectl activate` to keep it.
  - A hang rather than a failed boot needs a hardware watchdog to reset the box **[subjective]**.
  - Config and state belong in their own dataset, outside the boot environment, so a rollback doesn't revert them. This is the same lesson as bootc's `/etc` **[subjective]**.
  - It is less code than the mkosi + systemd-sysupdate pipeline **[subjective]**.
- **Boot loader updates are manual.** A patch to make freebsd-update refresh the EFI and BIOS loaders is still under review ([D58990][d58990]). OPNsense hit the same gap in 26.7 ([notes][opn-267]).

**Read-only root and image building:**

- NanoBSD builds appliance images where "everything is read-only at run-time". It has two code partitions and a `/cfg` partition, with `/etc` and `/var` on memory disks ([NanoBSD][nanobsd]).
- Its update scripts switch the MBR active partition with `gpart set -a active` ([updatep1][nanobsd-updatep1]). UEFI support for that A/B switch **[unverified]**.
- The OPNsense nano image, also an MBR image, failed to boot under UEFI firmware and booted under BIOS **[tested]**.
- The 15.0 release images "were all generated without requiring root privilege" ([15.0 announcement][ann-150]). Building base from source on Linux or macOS is supported through `tools/build/make.py` ([make.py][src-makepy]). Assembling an image from binary packages on a Linux CI runner was not tried **[unverified]**.

**pf versus nftables:**

- 15.0's pf "now supports the OpenBSD style NAT syntax" (`nat-to`, `rdr-to`, `binat-to` on `pass` and `match` rules). It also has a `net.pf.default_to_drop` tunable ([15.0 notes][rn-150]).
- pf has layer-2 `ether` rules ([pf.conf(5)][man-pfconf]).
- if_bridge has VLAN filtering with per-member `untagged` and `tagged` settings, comparable to Linux's `vlan_filtering` ([ifconfig(8)][man-ifconfig]).
- Both firewalls cover what the appliance needs: tables or sets per access group, redirects for interception, rejects, and killing a device's states **[subjective]**.
- pf is mature, but it had two advisories in 2026 ([advisories][fbsd-adv]).

**Wi-Fi access point (the decisive weak spot):**

- **LinuxKPI drivers can't be access points.** linuxkpi_wlan(4) lists one operating mode, `sta` ([man page][man-lkpi]). It carries iwlwifi, rtw88, rtw89, mt7921 and ath10k, which covers modern Intel, Realtek, MediaTek and Qualcomm 802.11ac/ax chips.
  - The iwx(4) Wi-Fi 6 driver documents station and monitor modes only ([iwx(4)][man-iwx]).
  - ath10k "currently only supports 802.11 a/b/g modes" ([ath10k(4)][man-ath10k]).
  - 15.0 and 15.1 improved these drivers for clients: VHT on iwlwifi, and updates to Linux 7.0 drivers ([15.0 notes][rn-150], [15.1 notes][rn-151]).
- **Host AP mode exists on older native drivers.** ath(4) does "host-based access point operation" with 802.11n on AR5416 and later ([ath(4)][man-ath]). rtwn(4) supports `hostap` ([rtwn(4)][man-rtwn]); whether its VHT works in host AP mode **[unverified]**.
- **No per-station VLANs in hostapd on FreeBSD:**
  - Base hostapd is 2.11 and ports hostapd is 2.12. Both use the `bsd` driver ([Makefile.inc][src-wpa-mk], [port Makefile][port-hostapd]).
  - Per-station VLANs need the driver to create per-VLAN interfaces (`if_add`) and move a station onto one (`set_sta_vlan`). nl80211 implements both ([driver_nl80211.c][src-nl80211]); `wpa_driver_bsd_ops` implements neither, and the ports patch adds no VLAN code ([driver_bsd.c][src-driver-bsd], [port patch][port-hostapd-patch]).
  - So `wpa_psk_file` with `vlanid=` and RADIUS-assigned Wi-Fi VLANs, the core of ticket #22's recommendation, can't work on a FreeBSD access point **[inference]**.
  - Base hostapd is also built without `CONFIG_SAE`, so no WPA3-Personal; the port enables it ([Makefile.inc][src-wpa-mk], [port Makefile][port-hostapd]).

**VM lab and simulated Wi-Fi:**

- **Wired is fine.** FreeBSD 15.1 boots under the lab's QEMU/KVM setup (q35, OVMF, virtio disk, serial console) **[tested]**. The lab's design keeps bridges, taps, namespaces and QMP `set_link` on the host side, so the guest OS doesn't matter for wired tests **[inference]** ([VM lab research][vm-lab]).
- **Wi-Fi is not.** The lab plans mac80211_hwsim inside the appliance VM ([VM lab research][vm-lab]), which is Linux-only. FreeBSD's equivalent, wtap(4), supports only mesh and ad-hoc on stable/15 ([source][wtap-15]). Host AP and WPA landed on `main` on 2026-06-16 ([commit][wtap-commit]), so the earliest release with it would be 16.0 **[inference]**.
- Like hwsim, wtap radios live in one kernel, so vwifi-style links to a client VM would need new work **[inference]**.

**Raspberry Pi 5:**

- The arm64 RPI image config lists device trees for the Pi 2, 3, Zero 2 W, 4 and CM4 only, on `releng/15.1` and on `main` ([RPI.conf][rpi-conf]).
- GitHub code search of `freebsd-src` finds BCM2712 only in imported device-tree sources, and no RP1 driver **[tested]**. Pi 5 support is absent.
- The FreeBSD wiki page for the Raspberry Pi blocks automated fetches, so its status table was not read **[unverified]**.

**Secure Boot, TPM and verified boot:**

- **No signed boot chain.** FreeBSD has no Microsoft-signed shim. The Foundation's guide signs an embedded loader-plus-kernel with uefisign(8) and enrols one's own keys, and says "currently there is no support" for the loader verifying the kernel ([Foundation][fbsd-sb]). The guide's date is not shown **[unverified as current]**.
- Debian ships a Microsoft-signed shim ([Debian][deb-sb]).
- **TPM:** the tpm(4) driver exists, with TPM 2.0 (`tpm20`, CRB and TIS) sources in the tree ([tpm(4)][man-tpm], [source][src-tpm]). Measured boot through the loader **[unverified]**.

**NICs:**

- igc(4) supports the I225 family and I226-LM and friends at 2.5 Gb/s ([igc(4)][man-igc]).
- 15.0 fixed attach for I226-K and added adaptive interrupt moderation ([15.0 notes][rn-150]).

**Rust:**

- `x86_64-unknown-freebsd` and `aarch64-unknown-freebsd` are "Tier 2 with host tools": "guaranteed to build", with release binaries but "automated tests are not always run" ([platform support][rust-tiers]).
- The target maintainers commit "that rustc will run on all currently supported releases of FreeBSD" ([FreeBSD target][rust-freebsd]).
- Our binary is built in CI with our own toolchain either way, so this is a small risk **[subjective]**.

### OPNsense or pfSense as the base

Building Wrenway on top of OPNsense or pfSense is a poor fit **[subjective]**:

- Both own the daemon configs through their PHP layers and `config.xml`. Our platform adapter would fight them or drive their APIs, which makes the HAL depend on another product's release train.
- OPNsense has no unattended installer. An earlier private project had to bake `config.xml` into a live image and use the interactive installer.
- pfSense CE lacks boot environments, and its source trails its releases ([boot environments][pf-be], [ports tree][pf-ports]).
- What they prove is that **plain FreeBSD + pf + Unbound + Kea + FreeRADIUS** makes a good wired router. A vanilla FreeBSD platform adapter could reuse their lessons without their code.

## Impact on decisions already made

| Decision | On Debian 13 | On FreeBSD 15.1 |
|---|---|---|
| **RADIUS-assigned VLANs on switches (MAB, ticket #23)** | FreeRADIUS 3.2.7 | Unaffected: FreeRADIUS 3.2.10 in ports ([pkg repo][pkg-repo]). OPNsense ships an `os-freeradius` plugin with per-user VLANs ([plugin][opn-fr-plugin]). The switch does the VLAN work; the appliance OS only answers RADIUS |
| **Per-device Wi-Fi keys and VLAN by key or MAC through hostapd (ticket #22)** | Works through nl80211 | **Breaks if the appliance is the access point.** No AP mode on modern drivers, and no per-station VLANs in hostapd's BSD driver (see above). It still works if every access point is an external OpenWrt box, because hostapd then runs on Linux there |
| **LLDP and SNMP (ticket #20)** | lldpd, net-snmp | Unaffected. lldpd lists FreeBSD as supported ([README][lldpd]); 1.0.21 in ports, two releases behind upstream 1.0.23 ([releases][lldpd-rel]). bsnmpd in base, net-snmp 5.9.5.2 in ports |
| **iperf3 to access points (ticket #20)** | Available | Unaffected: 3.22, the latest upstream ([pkg repo][pkg-repo], [release notes][iperf-rel]). OPNsense ships an iperf plugin ([26.7 notes][opn-267]) |
| **Captive-portal interception** ([captive portal research][captive]) | nftables redirect + DNS | Unaffected **[inference]**. pf has `rdr-to` for DNS and HTTP and `block return` for the fast reject ([pf.conf(5)][man-pfconf]). OPNsense runs a captive portal on FreeBSD without kernel patches ([fork][opn-fork]) |
| **VM lab: plain QEMU/KVM in unprivileged Linux namespaces ([research][vm-lab])** | As designed | Wired tests unaffected; FreeBSD boots in the same QEMU setup **[tested]** |
| **VM lab: simulated Wi-Fi with mac80211_hwsim** | As designed | **Breaks.** No hwsim; wtap host AP only on 16-CURRENT ([commit][wtap-commit]) |
| **Raspberry Pi 5 as a later platform** | Open question in the base OS research | No Pi 5 support. A Pi 5 platform would need Linux anyway, which the per-platform adapter allows **[subjective]** |
| **Schedules and pauses must cut existing connections** | conntrack must be flushed per device **[unverified]** | pf states must be killed per device (`pfctl -k`). An earlier private project saw an OPNsense rule turned off through the API keep existing pf states until they were killed ([lessons](#lessons-from-an-earlier-opnsense-lab)) |

## Boot tests [tested]

All runs used KVM, QEMU 8.2.2, the q35 machine, 2 vCPUs, a serial console, a virtio disk and no NIC, with a throwaway overlay on each image. "To prompt" is wall time from QEMU start to the `login:` prompt. Images were checked against their published SHA-256 checksums.

| Image | Firmware | RAM given | To prompt | RAM in use after boot (`top`) | Disk |
|---|---|---|---|---|---|
| FreeBSD 15.1-RELEASE `amd64-zfs.qcow2` | UEFI (OVMF) | 1 GB | 15.8 s with the loader's 10 s autoboot countdown; **6.4 s** with it skipped (menu at 1.2 s) | 12 MiB active, 196 MiB wired including a 46 MiB ZFS ARC: about **160 MiB** without the ARC, 220 MiB with it | 2.84 GB used on `zroot/ROOT/default`; 500 base packages (pkgbase) |
| OPNsense 26.7 `nano-amd64.img` | UEFI | 2 GB | **Did not boot.** The firmware found no bootable EFI partition and dropped to the EFI shell | — | — |
| OPNsense 26.7 `nano-amd64.img` | BIOS (SeaBIOS) | 2 GB | **33.3 s**, including a 3 s loader countdown, the "configuration importer" key window and the "manual interface assignment" key window, which appeared because the VM had no NIC | 138 MiB active, 315 MiB wired (UFS, no ARC): about **450 MiB** | 2.0 GB used of 2.8 GB UFS root; `/var/log` and `/tmp` on tmpfs |
| Debian 13.7 `nocloud` (from the [base OS research][base-os]) | UEFI | 1 GB | 12.1 s; 3.6 s in `systemd-analyze` | 211 MiB (`free` used) | 617 MB used |

Notes:

- FreeBSD's "wired" memory holds the kernel and the ZFS ARC. Debian's `free` "used" leaves out the page cache. The numbers are close in kind, not identical.
- The OPNsense 26.7 image shipped FreeBSD 15.1-RELEASE-p1 and the package versions in the [table](#package-versions) **[tested]**.

## Lessons from an earlier OPNsense lab

An earlier private project ran OPNsense 26.7 on a NUC-class box and in VMs. What carries over:

- **Inter-VLAN routing at line rate.** Routing between two VLANs on one gigabit NIC reached about 928 Mbit/s, with one core at about 50 %. FreeBSD and pf were not the bottleneck at gigabit.
- **States outlive rules.** Turning a group's internet rule off through the API stopped new connections only. Existing connections ran on until the device's pf states were killed, which cut them within about 10 s. Any pf-based platform adapter must kill states on pause and on schedule start.
- **No snapshot before updates.** The scheduled minor update took no ZFS snapshot first. Snapshot-then-update-then-health-check had to be scripted.
- **Install and console are clumsy.** There is no unattended install. The nano image starts the config importer if any key arrives during boot, which this note's boot log also shows **[tested]**. Pasting config over a serial console had to go line by line.
- **Moving from VM to hardware means renaming interfaces.** Going from a VM (`vtnet`/`em`) to hardware (`igc`/`em`) meant reassigning interfaces, because VLANs name their parent device.

## Verdict

**Keep Debian 13 with our own A/B images built by mkosi as the first platform's base. Don't move to FreeBSD.** **[subjective]**

Why FreeBSD loses for the first platform:

1. **Wi-Fi.**
   - The appliance's design has it serve Wi-Fi itself: the setup Wi-Fi in the captive-portal flow, hwsim in the VM lab, and per-device keys mapped to VLANs (ticket #22).
   - On FreeBSD there is no 802.11ac/ax access point. hostapd can't put a station on a VLAN. Both FreeBSD router distributions tell users to buy external access points.
2. **Testing.** The VM lab's simulated Wi-Fi has no FreeBSD 15 counterpart.
3. **Hardware path.** There is no Raspberry Pi 5 support.
4. **Boot security.** There is no signed shim, so Secure Boot means enrolling our own keys on every box.
5. **Base-system patch lag.** `local_unbound` in 15.1 lacks three Unbound security batches. This one is avoidable by using ports **[subjective]**.

What FreeBSD does better, and what to borrow:

- **Rollback.** ZFS boot environments with boot-once activation are a complete A/B-with-fallback mechanism today. This is the strongest argument for FreeBSD. The Debian pipeline should match its behaviour: try once, health-check, then commit.
- **Fresh packages.** Kea 3.2, hostapd 2.12, FreeRADIUS 3.2.10, and same-day Unbound in ports. On Debian this argues for backports or our own builds of Kea and hostapd.
- **pf and the router distributions' experience.** OPNsense and pfSense show FreeBSD + pf is a solid wired router.

When FreeBSD would make sense **[subjective]**:

- As a later, **wired-only** platform: a vanilla FreeBSD 15 (pkgbase + ZFS boot environments + ports daemons) whose platform adapter declares "no local Wi-Fi" in the HAL, with every access point external (OpenWrt).
- The HAL already allows a different OS per platform.
- Revisit Wi-Fi when FreeBSD 16 ships wtap host AP mode, if LinuxKPI gains AP mode, and if hostapd's BSD driver gains per-station VLANs.

## Open questions

1. **Does the first platform serve Wi-Fi itself, or only through external access points?** If only external, most of FreeBSD's disadvantage disappears. Pi 5, Secure Boot and the VM-lab Wi-Fi tests remain against it.
2. **Should the Debian pipeline copy the boot-environment model?** For example, btrfs or ZFS-on-Linux snapshots, or systemd boot counting with a try-once entry. Ticket #11's open question 1 should weigh this.
3. **How do we ship Kea 3.x and hostapd 2.11+ on Debian 13?** Backports, our own builds, or a newer base.
4. **Is FreeBSD's `local_unbound` lag a policy or an oversight?** Ask on a FreeBSD security list if a FreeBSD platform is ever planned **[unverified]**.
5. **Raspberry Pi 5 status from the FreeBSD wiki**, which blocks automated fetches. Read it by hand if a FreeBSD Pi platform is ever considered.

## Sources

[base-os]: https://github.com/aquamoth/wrenway/blob/research/base-os-candidates/docs/research/base-os-candidates.md
[vm-lab]: https://github.com/aquamoth/wrenway/blob/research/vm-lab-for-agents/docs/research/vm-lab-for-agents.md
[captive]: https://github.com/aquamoth/wrenway/blob/research/captive-portal-and-wan-detection/docs/research/captive-portal-and-wan-detection.md
[owrt-readme]: https://github.com/openwrt/openwrt/blob/main/README.md
[turris-ver]: https://docs.turris.cz/basics/tos-versions/
[turris-schnapps]: https://docs.turris.cz/geek/schnapps/schnapps/
[glinet]: https://docs.gl-inet.com/router/en/4/
[opn-267]: https://docs.opnsense.org/releases/CE_26.7.html
[opn-161]: https://docs.opnsense.org/releases/CE_16.1.html
[opn-hbsd]: https://forum.opnsense.org/index.php?topic=22761.0
[opn-fork]: https://docs.opnsense.org/history/thefork.html
[opn-updates]: https://docs.opnsense.org/manual/updates.html
[opn-snap]: https://docs.opnsense.org/manual/snapshots.html
[opn-update-man]: https://github.com/opnsense/update/blob/master/src/update/opnsense-update.8
[opn-revert-man]: https://github.com/opnsense/update/blob/master/src/revert/opnsense-revert.8
[opn-wifi]: https://docs.opnsense.org/manual/wireless.html
[opn-fr-plugin]: https://github.com/opnsense/plugins/tree/master/net/freeradius
[pf-versions]: https://docs.netgate.com/pfsense/en/latest/releases/versions.html
[pf-290]: https://docs.netgate.com/pfsense/en/latest/releases/2-9-0.html
[pf-be]: https://docs.netgate.com/pfsense/en/latest/backup/zfsbe/index.html
[pf-be-how]: https://docs.netgate.com/pfsense/en/latest/backup/zfsbe/how.html
[pf-ap]: https://docs.netgate.com/pfsense/en/latest/wireless/suitability.html
[pf-ports]: https://github.com/pfsense/FreeBSD-ports/commits/devel
[vyos-hist]: https://docs.vyos.io/en/latest/introducing/history.html
[ipfire]: https://www.ipfire.org/about
[unifi-rss]: https://community.ui.com/rss/releases/UDM%20firmware/b0f0a740-021e-4027-a778-ceba983be74b
[mt-spec]: https://help.mikrotik.com/docs/spaces/ROS/pages/19136707/Software+Specifications
[fw-gold]: https://github.com/firewalla/firewalla/tree/master/platform/gold/files
[junos-evo]: https://www.juniper.net/documentation/us/en/software/junos/overview-evo/topics/concept/evo-overview.html
[tnsr]: https://docs.netgate.com/tnsr/en/latest/intro/index.html
[fbsd-rel]: https://www.freebsd.org/releases/
[fbsd-sec]: https://www.freebsd.org/security/
[fbsd-adv]: https://www.freebsd.org/security/advisories/
[sa-2633]: https://security.freebsd.org/advisories/FreeBSD-SA-26:33.unbound.asc
[rn-150]: https://www.freebsd.org/releases/15.0R/relnotes/
[rn-151]: https://www.freebsd.org/releases/15.1R/relnotes/
[ann-150]: https://www.freebsd.org/releases/15.0R/announce/
[ann-151]: https://www.freebsd.org/releases/15.1R/announce/
[man-bectl]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/sbin/bectl/bectl.8
[man-zfsbootcfg]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/sbin/zfsbootcfg/zfsbootcfg.8
[man-freebsd-base]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/share/man/man7/freebsd-base.7
[man-lkpi]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/share/man/man4/linuxkpi_wlan.4
[man-iwx]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/share/man/man4/iwx.4
[man-ath]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/share/man/man4/ath.4
[man-ath10k]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/share/man/man4/ath10k.4
[man-rtwn]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/share/man/man4/rtwn.4
[man-igc]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/share/man/man4/igc.4
[man-tpm]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/share/man/man4/tpm.4
[man-pfconf]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/share/man/man5/pf.conf.5
[man-ifconfig]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/sbin/ifconfig/ifconfig.8
[src-tpm]: https://github.com/freebsd/freebsd-src/tree/releng/15.1/sys/dev/tpm
[src-wg]: https://github.com/freebsd/freebsd-src/tree/releng/15.1/usr.bin/wg
[src-wpa-mk]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/usr.sbin/wpa/Makefile.inc
[src-hostapd-ver]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/contrib/wpa/src/common/version.h
[src-driver-bsd]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/contrib/wpa/src/drivers/driver_bsd.c
[src-nl80211]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/contrib/wpa/src/drivers/driver_nl80211.c
[src-makepy]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/tools/build/make.py
[wtap-commit]: https://github.com/freebsd/freebsd-src/commit/d4de0a69a92e560c77df83d7b342566ce353792c
[wtap-15]: https://github.com/freebsd/freebsd-src/blob/stable/15/sys/dev/wtap/if_wtap.c
[rpi-conf]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/release/arm64/RPI.conf
[nanobsd]: https://docs.freebsd.org/en/articles/nanobsd/
[nanobsd-updatep1]: https://github.com/freebsd/freebsd-src/blob/releng/15.1/tools/tools/nanobsd/Files/root/updatep1
[unbound-releng]: https://github.com/freebsd/freebsd-src/commits/releng/15.1/contrib/unbound
[unbound-stable15]: https://github.com/freebsd/freebsd-src/commits/stable/15/contrib/unbound
[fbsd-sb]: https://freebsdfoundation.org/freebsd-uefi-secure-boot/
[d58990]: https://reviews.freebsd.org/D58990
[deb-sb]: https://wiki.debian.org/SecureBoot
[pkg-repo]: https://pkg.freebsd.org/FreeBSD:15:amd64/
[port-hostapd]: https://github.com/freebsd/freebsd-ports/blob/main/net/hostapd/Makefile
[port-hostapd-patch]: https://github.com/freebsd/freebsd-ports/blob/main/net/hostapd/files/patch-src_drivers_driver__bsd.c
[ports-unbound]: https://github.com/freebsd/freebsd-ports/commits/main/dns/unbound
[ports-unbound-q4]: https://github.com/freebsd/freebsd-ports/commits/2026Q4/dns/unbound
[ports-dnsmasq]: https://github.com/freebsd/freebsd-ports/commits/main/dns/dnsmasq
[vuxml]: https://github.com/freebsd/freebsd-ports/blob/main/security/vuxml/vuln/2026.xml
[cve-93007]: https://cveawg.mitre.org/api/cve/CVE-2026-93007
[unbound-rel]: https://github.com/NLnetLabs/unbound/releases/tag/release-1.26.2
[rust-tiers]: https://github.com/rust-lang/rust/blob/main/src/doc/rustc/src/platform-support.md
[rust-freebsd]: https://github.com/rust-lang/rust/blob/main/src/doc/rustc/src/platform-support/freebsd.md
[lldpd]: https://github.com/lldpd/lldpd/blob/master/README.md
[iperf-rel]: https://github.com/esnet/iperf/blob/master/RELNOTES.md
[lldpd-rel]: https://github.com/lldpd/lldpd/releases

| Label | URL |
|---|---|
| base-os, vm-lab, captive | Earlier Wrenway research branches on github.com/aquamoth/wrenway |
| owrt-readme | https://github.com/openwrt/openwrt/blob/main/README.md |
| turris-ver, turris-schnapps | https://docs.turris.cz/ |
| glinet | https://docs.gl-inet.com/router/en/4/ |
| opn-* (docs) | https://docs.opnsense.org/ |
| opn-hbsd | https://forum.opnsense.org/index.php?topic=22761.0 |
| opn-update-man, opn-revert-man | https://github.com/opnsense/update |
| opn-fr-plugin | https://github.com/opnsense/plugins/tree/master/net/freeradius |
| pf-* | https://docs.netgate.com/pfsense/en/latest/ |
| pf-ports | https://github.com/pfsense/FreeBSD-ports (branch `devel`) |
| vyos-hist | https://docs.vyos.io/en/latest/introducing/history.html |
| ipfire | https://www.ipfire.org/about |
| unifi-rss | https://community.ui.com/rss/releases/UDM%20firmware/… (UniFi OS – Dream Machines 6.0.17) |
| mt-spec | https://help.mikrotik.com/docs/spaces/ROS/pages/19136707/Software+Specifications |
| fw-gold | https://github.com/firewalla/firewalla/tree/master/platform/gold/files |
| junos-evo | https://www.juniper.net/documentation/us/en/software/junos/overview-evo/ |
| tnsr | https://docs.netgate.com/tnsr/en/latest/intro/index.html |
| fbsd-rel, fbsd-sec, fbsd-adv, rn-*, ann-* | https://www.freebsd.org/ |
| sa-2633 | https://security.freebsd.org/advisories/FreeBSD-SA-26:33.unbound.asc |
| man-*, src-*, wtap-*, rpi-conf, nanobsd-updatep1, unbound-* | https://github.com/freebsd/freebsd-src (branches `releng/15.1`, `stable/15`, `main`) |
| nanobsd | https://docs.freebsd.org/en/articles/nanobsd/ |
| fbsd-sb | https://freebsdfoundation.org/freebsd-uefi-secure-boot/ |
| d58990 | https://reviews.freebsd.org/D58990 |
| deb-sb | https://wiki.debian.org/SecureBoot |
| pkg-repo | https://pkg.freebsd.org/FreeBSD:15:amd64/ (`quarterly/data.pkg` and `latest/data.pkg`, read 2026-11-09) |
| port-*, ports-*, vuxml | https://github.com/freebsd/freebsd-ports |
| cve-93007 | https://cveawg.mitre.org/api/cve/CVE-2026-93007 |
| unbound-rel | https://github.com/NLnetLabs/unbound/releases/tag/release-1.26.2 |
| rust-tiers, rust-freebsd | https://github.com/rust-lang/rust/tree/main/src/doc/rustc/src |
| lldpd, lldpd-rel | https://github.com/lldpd/lldpd |
| iperf-rel | https://github.com/esnet/iperf/blob/master/RELNOTES.md |
