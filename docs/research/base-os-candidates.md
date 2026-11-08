# Base OS candidates for the appliance

Research date: 2026-11-08. Ticket: #11.

The question: which Linux base suits an appliance that runs our management system and leaves the routing to existing packages? The first targets are x86 boxes with two NICs. A Raspberry Pi 5 comes later. The appliance must work offline after a cold boot, update safely, and build and test in VMs.

How to read this:

- Claims link to primary sources: each project's docs, release pages, package indexes, source trees and security trackers.
- **[unverified]** means no primary source was found.
- **[tested]** means it was run on a Linux x86-64 workstation with KVM and QEMU 8.2.2 on 2026-11-08. Method and numbers are in [Boot tests](#boot-tests-tested).
- **[subjective]** marks a judgement.
- Some facts were first collected in an earlier private project and were checked again here.

## TL;DR

- **No base gives us everything.** The real choice is who builds the A/B image. Either a ready-made image system does it (bootc, Ubuntu Core, NixOS appliance images), or we build our own pipeline on a normal distribution (Debian with mkosi and systemd-sysupdate, or RAUC).
- **Shortlist:** (1) Debian 13 with our own A/B images built by mkosi, (2) CentOS Stream 10 bootc, with Fedora bootc as its faster sibling, (3) NixOS as a challenger, mainly for its VM test framework. Reasons are in [Shortlist](#shortlist).
- **Support windows differ a lot.**
  - Long: Debian 13 has security support to 2028-08-09 and LTS to 2030-06-30 ([Debian releases][deb-releases]). CentOS Stream 10 ends 2030-05-31 ([CentOS download][cs-download]). Ubuntu Core 26 gets 10 years ([Ubuntu Core support][uc-support]).
  - Medium: Alpine 3.24 main lasts to 2028-06-01 ([Alpine releases.json][alp-releases-json]). Each Leap 16 minor release gets 24 months ([Leap 16.1 release notes][leap-rn]).
  - Short: Fedora gets about 13 months ([Fedora lifecycle][fed-lifecycle]). NixOS gets 7 months ([NixOS 26.05][nix-2605]). MicroOS is rolling ([MicroOS][microos]).
- **Patch-speed probe:** Unbound 1.26.2 fixed five CVEs on 2026-10-21 ([release][unbound-rel]).
  - OpenWrt shipped it in 1 day, Debian and NixOS in 2, Fedora in 5.
  - By 2026-11-08 it had not reached Alpine 3.24, Buildroot or Yocto 6.0 (details in [Patch cadence](#patch-cadence-one-probe)).
  - Four dnsmasq CVEs published on 2026-10-29 are still open in every Debian suite ([Debian tracker][deb-dnsmasq]).
- **Ubuntu Core is out.** None of our daemons has a snap from its project or from Canonical in the store **[tested]**, so we would package and patch all of them. Production images with our own snaps also depend on a Canonical-run dedicated snap store ([dedicated store][uc-store]).
- **Alpine and OpenWrt are tiny and fast, but they lack systemd and built-in A/B rollback.** In the tests they used 34–47 MB of RAM and reached a console in 4–14 s **[tested]**. OpenWrt's sysupgrade wipes the system and restores saved config ([sysupgrade][owrt-sysupgrade]).
- **Buildroot and Yocto give the smallest read-only images.** The cost is that we become the distribution and own every CVE. Buildroot has no Kea package ([package tree][br-tree]).
- **bootc already gives image updates, rollback and offline USB updates, and every daemon we need is in CentOS Stream 10's base repos.** The costs:
  - The base image is about 0.9–1 GB compressed **[tested]**.
  - Automatic rollback with greenboot is young ([bootc docs][bootc-runtime], [greenboot-rs][greenboot-rs]).
  - Bootloader updates are manual ([Fedora bootc][fed-bootloader]).
- **Debian booted quickly in KVM.** It finished systemd boot in 3.6 s and used 211 MiB of RAM **[tested]**. It also has the strongest security tracking. But systemd-sysupdate is marked experimental ([man page][sd-sysupdate]). Some daemons are old: hostapd 2.10, and Kea 2.6, which ISC no longer lists as supported ([ISC download][isc-download]).
- **Rust fits every base.** We build our binary in CI with our own toolchain, so the base's Rust packages matter little. Debian gives its own Rust packages only "limited security support" ([Debian 13 release notes][deb-rn-limits]).

## Comparison table

Footprint figures marked **[tested]** come from [Boot tests](#boot-tests-tested). The others are download sizes from the linked listings.

| Candidate | Updates and rollback | Read-only root | Footprint and boot | Init and Rust fit | Support per release | VM testing |
|---|---|---|---|---|---|---|
| **Debian 13 "trixie"** | apt by default, not atomic. A/B images are our job: mkosi + systemd-sysupdate (experimental) or RAUC 1.13 ([mkosi man][mkosi-man], [sysupdate][sd-sysupdate], [madison][deb-madison-tools]) | Not by default. Possible with mkosi and `Verity=` ([mkosi man][mkosi-man]) | nocloud qcow2 389 MB ([cloud images][deb-cloud]). 3.6 s systemd boot, 211 MiB RAM used **[tested]** | systemd 257. rustc 1.85, 1.96 in backports ([madison][deb-madison]) | Security to 2028-08-09, LTS to 2030-06-30 ([releases][deb-releases]) | Official qcow2 images; `mkosi vm` boots a built image ([mkosi man][mkosi-man]); booted **[tested]** |
| **Alpine 3.24** | apk. Diskless mode boots read-only media into RAM and keeps changes in an lbu overlay ([diskless][alp-diskless]). No built-in A/B **[unverified]** | Diskless mode: root is tmpfs, boot media read-only ([diskless][alp-diskless]) | virt ISO 67 MB ([ISO list][alp-iso]). 4.0 s to login, 34 MiB RAM **[tested]** | OpenRC and musl, no systemd ([about][alp-about]; no `systemd` in the 3.24 index **[tested]**). rust 1.96.1 ([index][alp-index]) | main repo to 2028-06-01; community only until the next release ([releases][alp-releases], [json][alp-releases-json]) | virt ISO; `alpine-make-vm-image` ([repo][alp-make-vm]); booted **[tested]** |
| **NixOS 26.05** | Generations with boot-menu rollback. The manual says these are "not suited for appliances" and shows A/B images with `image.repart` instead. `systemd.sysupdate` options exist ([manual][nix-manual], [options][nix-options]) | `system.etc.overlay.mutable = false` and `image.repart.verityStore` options exist ([options][nix-options]) | Minimal installer ISO 1.75 GB ([channel][nix-iso]); not a fair proxy. Appliance size not measured | systemd. Modules for nftables, Kea, Unbound, hostapd, FreeRADIUS, chrony, WireGuard ([options][nix-options]) | 7 months; 26.05 ends 2026-12-31 ([announcement][nix-2605]) | NixOS tests boot one or more QEMU VMs per test; `nixos-rebuild build-vm` ([manual][nix-manual]) |
| **CentOS Stream 10 / Fedora bootc** | OCI image deployments, `bootc rollback`, an auto-update timer, offline updates from USB ([bootc rollback][bootc-rollback], [offline][bootc-offline], [auto-updates][fed-autoupdates]). Auto-rollback via greenboot-rs is new ([greenboot-rs][greenboot-rs]) | `/` and `/usr` read-only; `/etc` and `/var` writable ([filesystem][bootc-fs]) | Base image ~874 MiB (CS10) and ~994 MiB (Fedora 45), compressed **[tested]** | systemd 257 (CS10) and 262 (F45). Rust 1.98–1.99 ([CS10 listing][cs-appstream], [mdapi][fed-mdapi]) | CS10 to 2030-05-31 ([download][cs-download]). Fedora about 13 months; F45 to 2027-12-08 ([lifecycle][fed-lifecycle], [Bodhi][fed-bodhi-rel]) | bootc-image-builder makes qcow2/raw; boot with QEMU or libvirt ([Fedora docs][fed-qemu]) |
| **openSUSE MicroOS / Leap 16.1 Immutable** | transactional-update into btrfs snapshots, with rollback ([transactional-update][tu-readme]). health-checker rolls back failed boots ([health-checker][hc-readme]) | Yes ([MicroOS][microos], [Leap 16.1 notes][leap-rn]) | MicroOS kvm qcow2 547 MB ([appliances][microos-appl]). Needs ≥1 GB RAM and a ≥5 GB root ([MicroOS][microos]) | systemd 261 (Tumbleweed), 257 (Leap 16.1) ([Tumbleweed repo][tw-repo], [Leap repo][leap-repo]) | MicroOS rolling ([MicroOS][microos]). Leap 16 minors 24 months, yearly until 16.6 in 2031 ([notes][leap-rn], [announcement][leap-161]) | KVM/Xen images, Combustion for first boot ([get MicroOS][get-microos]) |
| **Ubuntu Core 26** | Snaps refresh transactionally; kernel and base use try-boot A/B; default refresh 4×/day ([transactions][snap-tx], [inside UC][uc-inside], [refresh control][uc-refresh]) | Snaps mounted read-only; seed and boot partitions read-only ([inside UC][uc-inside], [snaps][uc-snaps]) | amd64 image 503 MB xz ([cdimage][uc-cdimage]) | systemd in the base ([release notes][uc-rn]). Our code must be strict snaps; `firewall-control` and `network-control` don't auto-connect ([firewall][snap-fw], [network][snap-net]) | 10 years, 15 with a paid add-on ([support][uc-support]) | QEMU with OVMF and optional TPM ([test on QEMU][uc-qemu]) |
| **Buildroot / Yocto** | No package manager by design; whole-image upgrades ([Buildroot manual][br-manual]). Add RAUC, SWUpdate or Mender ([package tree][br-tree]) | Yocto has a read-only-rootfs feature ([Yocto][yocto-ro]); Buildroot **[unverified]** | Smallest possible; depends on our package set. Not measured | systemd optional. Cargo infrastructure in Buildroot ([manual][br-manual]); rust 1.94.1 in OE-core 6.0 ([tree][oecore-tree]) | Buildroot 2025.02 LTS to March 2028 ([download][br-download]). Yocto 6.0 to April 2030 ([releases][yocto-releases]) | Buildroot runtime test framework ([manual][br-manual]); Yocto `testimage` on QEMU ([runtime testing][yocto-test]) |
| **OpenWrt 25.12 (x86-64)** | sysupgrade wipes the system and restores saved config; no A/B on x86 ([sysupgrade][owrt-sysupgrade]) | squashfs root plus a writable overlay; failsafe and factory reset need it ([x86 guide][owrt-x86]) | 12 MB image ([downloads][owrt-dl]). 14.4 s to console, 47 MB RAM **[tested]** | procd, not systemd ([procd][owrt-procd]); musl toolchain **[tested]**. rust 1.96.0 in the feed ([Makefile][owrt-rust]) | EoL 1 year after release or 6 months after the next, whichever is later. Core packages only, not feeds ([security][owrt-sec]) | x86-64 image boots in QEMU **[tested]** |

### Package versions

These are the versions on 2026-11-08. "Upstream" is the newest upstream release. For Kea, ISC's stable branches are 3.2 (EOL July 2027) and 3.0 LTS (EOL June 2028); 2.6 is no longer listed ([ISC download][isc-download]).

| Base | nftables | dnsmasq | Kea | Unbound | hostapd | wireguard-tools | FreeRADIUS | chrony |
|---|---|---|---|---|---|---|---|---|
| **Upstream** | 1.1.7 ([nft][up-nft]) | 2.93 ([dnsmasq][up-dnsmasq]) | 3.2.1 / 3.0.5 LTS ([ISC][isc-download]) | 1.26.2 ([release][unbound-rel]) | 2.12, 2026-08-07 ([w1.fi][up-hostapd]) | 1.0.20260223 ([tags][up-wg]) | 3.2.10 ([tag][up-fr]) | 4.9 ([news][up-chrony]) |
| **Debian 13** ([madison][deb-madison]) | 1.1.3 | 2.91 + patches | 2.6.3; 3.0.3 in backports | 1.26.2 (security) | 2.10 | 1.0.20210914 | 3.2.7 | 4.6.1 |
| **Alpine 3.24** ([index][alp-index]) | 1.1.6 | 2.92_p2 | 3.0.3 | 1.25.2-r2 | 2.11 | 1.0.20260223 | 3.0.27 | 4.8 |
| **NixOS 26.05** ([nixpkgs][nix-pkgs]) | 1.1.6 | 2.93 | 3.0.3 | 1.26.2 | 2.11 | 1.0.20260223 | 3.2.8 | 4.8 |
| **Fedora 45** ([mdapi][fed-mdapi], [Bodhi][fed-bodhi-unbound]) | 1.1.6 | 2.93 | 3.2.0 | 1.26.2 (update 2026-10-26) | 2.11 | 1.0.20260223 | 3.2.8 | 4.9 |
| **CentOS Stream 10** ([AppStream][cs-appstream], [BaseOS][cs-baseos]) | 1.1.5 | 2.90 + patches | 3.0.3 | 1.26.1 | 2.11 | 1.0.20250521 | 3.2.8 | 4.9 |
| **Tumbleweed (MicroOS)** ([repo][tw-repo]) | 1.1.7 | 2.93 | 3.2.0 | 1.26.2 | 2.12 | 1.0.20260223 | 3.2.8 | 4.9 |
| **Leap 16.1** ([repo][leap-repo]) | 1.1.3 | 2.93 | 3.0.3 | 1.25.2 | 2.11 (tag `bp161`, likely Backports **[unverified]**) | 1.0.20210914 | 3.2.5 | 4.8 |
| **Ubuntu Core 26** | No snap | No snap | No snap | No snap | No snap | No snap | No snap | No snap |
| **Buildroot 2025.02 LTS** ([.mk files][br-pkg]) | 1.1.0 | 2.93 | No package | 1.26.1 | 2.12 | 1.0.20210914 | 3.2.6 | 4.6.1 |
| **Yocto 6.0 "Wrynose"** ([meta-oe][metaoe-tree], [OE-core][oecore-tree]) | 1.1.6 | 2.93 | 3.0.3 | 1.24.2 + 35 CVE patches | 2.11 | 1.0.20260223 | 3.2.8 | 4.8 |
| **OpenWrt 25.12** ([core][owrt-core], [feed][owrt-feed]) | 1.1.6 | 2.93 | 3.0.4 (feed) | 1.26.2 (feed) | git snapshot 2025-08-26 | 1.0.20260223 | 3.2.10 (feed) | 4.8 (feed) |

The Ubuntu Core row: the store has no snap named `nftables`, `hostapd`, `kea`, `unbound`, `dnsmasq`, `chrony`, `freeradius` or `wireguard` **[tested]** ([store API][snap-api]). Keyword searches find only a few snaps by individual publishers, such as `dhcp-kea` and `freeradius-server`. None comes from the upstream projects or Canonical **[tested]**. Canonical's `network-manager` snap does exist, with a `26/stable` track at 1.54.3 **[tested]**.

## Patch cadence: one probe

Release cadence alone doesn't show how fast fixes arrive. One recent security release was traced through each base:

- **The release:** Unbound 1.26.2 came out on 2026-10-21 ([release][unbound-rel]). It fixed CVE-2026-35501, -50106, -96405, -97206 and -109125 ([DSA-6581-1][deb-dsa-6581]).
- **The CVEs reach far back.** Four of the five affect every version "up to and including 1.26.1"; one starts at 1.22.0 ([Debian tracker][deb-unbound]). So older branches need patches too, not only newer ones.

| Base | When the fix arrived |
|---|---|
| OpenWrt 25.12 feed | 2026-10-22, update to 1.26.2 ([commits][owrt-unbound-commits]) |
| Debian 13 | 2026-10-23, DSA-6581-1 with 1.26.2 in trixie-security ([DSA list][deb-dsa]) |
| NixOS 26.05 | 2026-10-23 on `release-26.05` ([commits][nix-unbound-commits]) |
| Fedora 43–46 | Updates to 1.26.2 submitted 2026-10-26 ([Bodhi][fed-bodhi-unbound]) |
| Tumbleweed | 1.26.2 in the repo; date not checked ([repo][tw-repo]) |
| CentOS Stream 10 | Still 1.26.1-2; backported patches not checked **[unverified]** ([listing][cs-appstream]) |
| Leap 16.1 | 1.25.2; patch state not checked **[unverified]** ([repo][leap-repo]) |
| Alpine 3.24 | Not yet. 1.25.2-r2 lists no fix for these five, or for seven from the September batch ([APKBUILD][alp-unbound]) |
| Yocto 6.0 | Not yet. 1.24.2 carries 35 CVE patches, none for these five ([recipe][yocto-unbound]) |
| Buildroot | Not yet. Both 2025.02.x and master are at 1.26.1 ([commits][br-unbound]) |

Other signals:

- **Debian rebased Unbound in stable.** trixie went from 1.22.0 to 1.26.1 and then 1.26.2 through security updates ([DSA list][deb-dsa], [madison][deb-madison]). Debian lists 49 Unbound CVEs from 2026, all fixed in trixie ([tracker][deb-unbound]).
- **dnsmasq is a steady stream.** Six CVEs were fixed in May 2026: Debian the same day (DSA-6264-1), OpenWrt one day later ([DSA list][deb-dsa], [OpenWrt commits][owrt-dnsmasq-commits]). Four more, published 2026-10-29, are open in every Debian suite ([tracker][deb-dnsmasq], [CVE-2026-93007][cve-93007]).
- **The other daemons were quiet in Debian.** In 2025–2026 there were no DSAs for nftables, Kea, wpa (hostapd), WireGuard, FreeRADIUS or chrony. Their trixie updates came through point releases, as the `+deb13uN` versions show ([DSA list][deb-dsa], [madison][deb-madison]).

## Candidates

### Debian 13 "trixie"

- **Release:** 13.0 came out on 2025-08-09; 13.7 on 2026-09-12. Security support ends 2028-08-09, LTS ends 2030-06-30, and paid ELTS runs to 2035-06-30 ([Debian releases][deb-releases], [LTS][deb-lts]).
- **Updates:** Debian has no image-based updates out of the box. The pieces for our own are packaged in trixie:
  - mkosi 25.3 and RAUC 1.13 ([madison][deb-madison-tools]);
  - systemd-repart, and systemd-sysupdate in `systemd-container` ([package][deb-sysupdate-pkg]).
- **systemd-sysupdate:**
  - It keeps versions of partitions or files side by side "in an A/B (or even: A/B/C, A/B/C/D/, …) style" ([man page][sd-sysupdate]).
  - It can pull from a URL with `SHA256SUMS.gpg` signatures, or from a local directory, which suits offline updates ([sysupdate.d][sd-sysupdate-d]).
  - Its man page says: "This component is experimental and subject to change" ([man page][sd-sysupdate]).
  - Automatic rollback would come from systemd's boot counting ([Automatic Boot Assessment][sd-boot-assess]).
- **mkosi:**
  - It builds Debian, Fedora, CentOS, openSUSE and Ubuntu images, but not Alpine.
  - It has a `vm` verb to boot an image in QEMU and a `sysupdate` verb.
  - It supports dm-verity through systemd-repart's `Verity=` ([mkosi man][mkosi-man]).
  - Latest release: v27.1 on 2026-09-28; trixie has 25.3 ([GitHub][mkosi], [madison][deb-madison-tools]).
- **Packages:** All our daemons are in main. hostapd is 2.10, two releases behind upstream. Kea is 2.6.3, a branch ISC no longer lists; 3.0.3 is in backports ([madison][deb-madison], [ISC download][isc-download]).
- **Rust:** Debian's Go and Rust packages get "limited security support" because of static linking ([Debian 13 release notes][deb-rn-limits]). This barely affects us: our binary is built and patched by us either way **[subjective]**.
- **First boot:** the nocloud image stopped at systemd-firstboot's wizard on the serial console until credentials were passed in **[tested]**. An appliance image must preseed this.

### Alpine 3.24

- **Release:** 3.24.0 came out on 2026-06-09, with 3.24.4 on 2026-11-05 ([releases.json][alp-releases-json]).
- **Support:** releases come every May and November. main is supported for about 2 years and community only until the next release ([Alpine releases][alp-releases]). All our daemons are in main ([index][alp-index]).
- **Base:** musl, busybox and OpenRC ([about][alp-about]). The 3.24 main and community indexes have no `systemd` package **[tested]**. We would lose systemd's sandboxing, credentials, networkd and sysupdate **[subjective]**.
- **Updates:** diskless mode loads the whole system into RAM from read-only media and saves changes as an apkovl overlay with `lbu` ([Diskless Mode][alp-diskless]). This is image-like, but there is no A/B switch or automatic rollback **[unverified]**.
- **Images:** custom ISOs come from `mkimage` profiles ([wiki][alp-mkimage]), and VM images from `alpine-make-vm-image` ([repo][alp-make-vm]).
- **Packages:** recent overall. FreeRADIUS is on the older 3.0 branch (3.0.27). Unbound lags on fixes (see the probe) ([APKBUILD][alp-unbound], [secdb][alp-secdb]).

### NixOS 26.05

- **Release:** 26.05 came out on 2026-05-30. It gets fixes "for seven months (up until 2026-12-31)". 25.11 stopped on 2026-06-30 ([announcement][nix-2605]). So we would upgrade the base twice a year.
- **Updates:** NixOS's own generation rollback "is not suited for appliances". The manual instead shows an appliance image built with `image.repart` and updated by replacing the image or via an A/B scheme ([manual][nix-manual]). `systemd.sysupdate`, `image.repart.verityStore` and `system.etc.overlay.mutable` are options ([options][nix-options]).
- **Testing:** the strongest of all candidates for agents **[subjective]**. NixOS tests are modules that start one or more QEMU VMs and drive them from a test script ([manual][nix-manual]). A two-NIC router with a client VM fits this model **[subjective]**.
- **Packages:** recent. Unbound 1.26.2 was on the stable branch two days after upstream ([commits][nix-unbound-commits]). Modules exist for every daemon we need ([options][nix-options]).
- **Design friction:** NixOS renders daemon configs at build time. Our platform adapter renders them at run time from the API's state. The two models must be reconciled, for example by having the adapter own the configs under `/var` **[subjective]**.
- **Size:** the 26.05 minimal installer ISO is 1.75 GB ([channel][nix-iso]). That says little about a trimmed appliance closure, which was not measured.

### CentOS Stream 10 and Fedora bootc

- **Model:**
  - bootc gives "transactional, in-place operating system updates using OCI/Docker container images" ([bootc][bootc-home]).
  - `bootc rollback` swaps the boot order to the previous deployment ([man page][bootc-rollback]).
  - A timer applies updates automatically by default ([Fedora bootc auto-updates][fed-autoupdates]).
  - On rollback, `/etc` reverts to that deployment's copy ([same page][fed-autoupdates]). So our configuration belongs in `/var` **[subjective]**.
- **Offline:** copy the OCI image to a USB drive, run `bootc switch --transport oci …` once, then `bootc upgrade --apply` ([offline updates][bootc-offline]).
- **Automatic rollback:**
  - The bootc docs still say "greenboot does not yet integrate with bootc" ([bootc docs][bootc-runtime]). But greenboot-rs describes itself as designed for bootc systems ([README][greenboot-rs]).
  - A bug where the first update from the Fedora IoT 44 stock image could never roll back was closed only on 2026-10-28 ([issue #217][greenboot-217]).
  - OSTree-backend boot counting exists. The composefs backend doesn't have it yet ([boot failure detection][bootc-bootfail]).
- **Bootloader:** "Updating the bootloader is not currently automatic." `bootupctl update` does it by hand ([Fedora bootc][fed-bootloader]).
- **Images:**
  - The "full" base images are large on purpose ([base images][fed-base]). Measured: ~874 MiB for CS10 and ~994 MiB for Fedora 45, compressed **[tested]**.
  - A "minimal" content set exists but isn't published on Quay ([base images][fed-base], [from scratch][fed-scratch]).
  - bootc-image-builder turns the container into qcow2 or raw disks ([QEMU and libvirt][fed-qemu]).
- **Packages:** CentOS Stream 10's BaseOS and AppStream have all of our daemons, with no EPEL needed. That includes hostapd 2.11, Kea 3.0.3, FreeRADIUS 3.2.8 and wireguard-tools ([AppStream][cs-appstream], [BaseOS][cs-baseos]). CentOS Stream is the upstream of RHEL ([base images][fed-base]).
- **Support:** CentOS Stream 10 ends 2030-05-31 ([download][cs-download]). Fedora 45 ends 2027-12-08 ([Bodhi][fed-bodhi-rel]).
- **Telemetry:** Fedora images count nodes ("Count Me"); CentOS bootc doesn't ([Fedora bootc][fed-countme]). This matters for a privacy-minded appliance **[subjective]**.

### openSUSE MicroOS and Leap 16.1 Immutable Mode

- **MicroOS** is a rolling release with a read-only root and btrfs snapshots; "rollback is simple" ([MicroOS][microos]). transactional-update applies a set of changes atomically or not at all ([README][tu-readme]). health-checker runs checks at boot and rolls back on failure, using systemd's boot assessment on BLS bootloaders ([README][hc-readme]).
- **Leap Micro is gone.** "Leap 16.1 in Immutable Mode replaces Leap Micro, and there will be no Leap Micro 6.3 or 7.0" ([announcement][leap-161]). Leap 16 minor releases each get 24 months, with yearly releases until 16.6 in 2031 ([release notes][leap-rn], [announcement][leap-161]).
- **Updates are package transactions, not images.** Each device resolves packages inside its own snapshot, so devices may not run the exact image we tested **[subjective]**. Custom images are built with KIWI ([KIWI][kiwi]).
- **Packages:** Tumbleweed is current. Leap 16.1 has older wireguard-tools (2021) and nftables 1.1.3. Its hostapd carries a `bp161` tag ([Leap repo][leap-repo]).
- **Size:** MicroOS needs at least 1 GB of RAM and a 5 GB root partition ([MicroOS][microos]).

### Ubuntu Core 26

- **Release:** 2026-05-14, based on Ubuntu 26.04 LTS ([release notes][uc-rn]). Support is 10 years, or 15 with a paid add-on ([support duration][uc-support]).
- **Updates:** snap refreshes are transactional ([transactions][snap-tx]). Kernel and base updates use A/B or try-boot ([inside Ubuntu Core][uc-inside]). Snaps refresh 4 times a day unless held ([refresh control][uc-refresh]).
- **Our packages:**
  - None of our daemons has a snap from its project or from Canonical in the store **[tested]** ([store API][snap-api]). We would snap them all and track their CVEs ourselves.
  - Our service needs `firewall-control` and `network-control`. Neither auto-connects ([firewall][snap-fw], [network][snap-net]).
- **Store dependency:**
  - Images are built from a signed model assertion. Local snaps need the `dangerous` grade ([custom snaps][uc-custom]).
  - Production fleets use a dedicated snap store tied to a Brand account. Setting up its Serial Vault "requires communicating with Canonical" ([dedicated store][uc-store]).
  - Cost and terms **[unverified]**.
  - For an open-source project that others may build, this is a poor fit **[subjective]**.

### Buildroot and Yocto

- **The model:** both build the whole root filesystem from source. Buildroot rejects binary packages on purpose. Whole-image upgrades guarantee "the image deployed … is the one that has been tested" ([Buildroot manual][br-manual]).
- **Updates:** A/B comes from RAUC, SWUpdate or Mender, which are all packaged ([package tree][br-tree]).
- **Support:** Buildroot LTS releases now last three years: 2025.02, 2027.02 and so on ([manual][br-manual]). 2025.02.x ends March 2028 ([download][br-download]). Yocto 6.0 "Wrynose" is LTS until April 2030; 5.0 "Scarthgap" until April 2028 ([releases][yocto-releases]).
- **Security is ours:**
  - Buildroot can report known CVEs with `make pkg-stats` ([manual][br-manual]). Yocto has `sbom-cve-check` ([vulnerabilities][yocto-vuln]).
  - The probe shows the lag we would inherit, or have to fix ourselves.
  - Buildroot has no Kea, only the ISC DHCP package `dhcp` ([package tree][br-tree]).
- **Testing:** Buildroot has a runtime test framework ([manual][br-manual]). Yocto's `testimage` boots images under QEMU with `runqemu` ([runtime testing][yocto-test]).
- **Fit:** best for small or flash-based hardware. Too much distribution work for a first x86 target **[subjective]**. Worth revisiting for low-memory hardware, which is out of scope for now.

### OpenWrt 25.12 as a base

- **Release:** 25.12 came out on 2026-03-06; 25.12.6 on 2026-10-18 ([security page][owrt-sec]).
- **Support:** a release reaches end of life one year after release, or six months after the next, whichever is later. That covers core packages only, "not the external package feeds" ([security page][owrt-sec]). Unbound, Kea, FreeRADIUS and chrony live in the feed ([feed][owrt-feed]).
- **Updates:** sysupgrade saves selected config files, wipes the file system, installs the new version and restores the config. Other packages must be reinstalled ([sysupgrade][owrt-sysupgrade]). x86 has no A/B. The squashfs image gives failsafe mode and factory reset ([x86 guide][owrt-x86]).
- **Fit:**
  - procd and musl, not systemd ([procd][owrt-procd]; toolchain seen in the boot log **[tested]**).
  - Its UCI system already renders daemon configs from one config tree. Our adapter would either write UCI or bypass it **[subjective]**.
- **Strength:** tiny and fast to boot **[tested]**. It also has a Raspberry Pi 5 target, `bcm2712` ([downloads][owrt-bcm27xx]).

## Boot tests [tested]

All runs used KVM, QEMU 8.2.2, the q35 machine, UEFI (OVMF), 2 vCPUs, a serial console and no NIC. "To prompt" is wall time from QEMU start, including firmware and the bootloader's menu wait. Images were checked against their published checksums.

| Image | RAM given | To prompt | In-guest timing | RAM used after boot | Disk |
|---|---|---|---|---|---|
| OpenWrt 25.12.6 `squashfs-combined-efi` | 512 MB | 14.4 s | procd init at 7.7 s kernel time | 47 MB (busybox `free`) | 86 MB overlay, 79.5 MB free |
| Alpine 3.24.4 `virt` ISO (diskless) | 512 MB | 4.0 s | — | 34 MiB | root is tmpfs, 11.4 MB used |
| Debian 13.7 `nocloud` qcow2, second boot | 1 GB | 12.1 s | `systemd-analyze`: 1.8 s kernel + 1.8 s userspace | 211 MiB | 617 MB used on `/` |

Notes:

- OpenWrt's time includes GRUB's menu wait and preinit's failsafe window.
- Debian's first boot needed `firstboot.*` credentials via SMBIOS. Without them it waited at a wizard.
- Not tested: NixOS, bootc, MicroOS, Ubuntu Core, Buildroot and Yocto.

The bootc sizes add up the compressed layers of the `linux/amd64` manifests for `quay.io/fedora/fedora-bootc:45` (65 layers) and `quay.io/centos-bootc/centos-bootc:stream10` (66 layers), read from the registry on 2026-11-08.

## Shortlist

1. **Debian 13, with our own A/B images built by mkosi.**
   - **For:**
     - It has the longest support of the three (2028, then LTS to 2030) and the best security tracking.
     - Every daemon we need is in main.
     - It booted in 3.6 s and used 211 MiB in a VM **[tested]**.
     - Most contributors know it **[subjective]**. Agents can boot built images with `mkosi vm`.
   - **Against:**
     - We own the update pipeline, and systemd-sysupdate is still "experimental". RAUC is the fallback.
     - Some daemons are old. hostapd 2.10 matters once Wi-Fi arrives. Kea 2.6 means we would use backports or dnsmasq.
     - Fixes can wait: four dnsmasq CVEs have been open for 10 days ([tracker][deb-dnsmasq]).
2. **CentOS Stream 10 bootc, with Fedora bootc as the faster-moving sibling.**
   - **For:**
     - Image updates, rollback, auto-update timers and offline USB updates already exist.
     - We build with Containerfiles, which agents know well **[subjective]**.
     - All daemons are in the base repos.
     - Support runs to 2030.
   - **Against:**
     - The base image is about 0.9 GB compressed.
     - Automatic rollback (greenboot-rs) is new. A bug that blocked rollback was fixed only on 2026-10-28 ([issue #217][greenboot-217]).
     - Bootloader updates are manual.
     - CentOS Stream is RHEL's upstream ([base images][fed-base]), so changes reach us before RHEL releases them **[subjective]**.
3. **NixOS, as a challenger for the build-and-test pipeline.**
   - **For:**
     - It has the best VM test framework of all candidates **[subjective]**.
     - One module per hardware model can describe each image **[subjective]**.
     - Its manual documents appliance images with A/B updates ([manual][nix-manual]).
     - Its packages are recent.
   - **Against:**
     - Each release gets only 7 months, so we would upgrade the base twice a year.
     - It is a steep learning curve for contributors.
     - Build-time configs clash with configs our adapter renders at run time.

Not shortlisted:

- **Ubuntu Core:** no maintained daemon snaps, and it depends on a Canonical store.
- **Alpine:** no systemd, no A/B, and Unbound lags on fixes.
- **OpenWrt:** procd and UCI, no A/B on x86, and feed packages are outside the support promise.
- **Buildroot and Yocto:** we would become the distribution.
- **MicroOS:** rolling, with no support period.
- **Leap 16.1 Immutable:** a credible runner-up with mature health-checker rollback. But updates are package transactions per device, not tested images.

## Open questions

1. **Which image pipeline?** mkosi with systemd-sysupdate or RAUC on Debian, or bootc on CentOS Stream 10? A prototype could answer it. It would build a two-NIC image for each, run an A/B update from a local file with no internet, force a failed boot, and watch the rollback in QEMU.
2. **What decides that a boot is healthy?** For example: our service is up, the LAN gets addresses, and the firewall is loaded. Who triggers rollback: systemd boot counting, greenboot-rs or health-checker?
3. **Where do configuration and state live, and how do they survive a rollback?** bootc reverts `/etc` on rollback ([auto-updates][fed-autoupdates]). A rolled-back image may meet a newer config schema.
4. **What is our patch duty?** Which advisories do we watch (DSA/DLA, CentOS errata, upstream lists)? How quickly must a rebuilt image ship, given dnsmasq's open CVEs?
5. **Which DHCP server?** Kea 3.0 LTS or dnsmasq. The base decides the versions available, for example Kea 2.6 in trixie.
6. **How are updates delivered and signed offline?** USB, a LAN peer, or a phone? Who holds the signing keys? Which release channels?
7. **What about the Raspberry Pi 5?**
   - OpenWrt has a `bcm2712` target ([downloads][owrt-bcm27xx]).
   - Ubuntu Core 24 added Pi 5 support ([release notes][uc-rn]).
   - Alpine publishes `rpi` images ([aarch64 list][alp-aarch64]). Pi 5 support for Alpine, Debian, CentOS Stream, Fedora and NixOS **[unverified]**.
8. **Should AlmaLinux or Rocky bootc images replace CentOS Stream** for a more RHEL-like cadence? Not researched **[unverified]**.
9. **What do Secure Boot, TPM and measured boot need on each shortlisted base?** Not researched.
10. **How do the shortlisted bases compare on boot time and RAM?** Neither bootc nor NixOS was measured yet. This should be part of the prototype.

## Sources

[deb-releases]: https://www.debian.org/releases/
[deb-lts]: https://wiki.debian.org/LTS
[deb-rn-limits]: https://www.debian.org/releases/trixie/release-notes/issues.en.html
[deb-madison]: https://qa.debian.org/madison.php?package=nftables+dnsmasq+isc-kea+unbound+wpa+wireguard+freeradius+chrony+systemd+rustc&s=bookworm,trixie,trixie-security,trixie-backports,forky&a=source
[deb-madison-tools]: https://qa.debian.org/madison.php?package=mkosi+rauc+systemd-repart+swupdate+ostree&s=trixie,forky
[deb-sysupdate-pkg]: https://packages.debian.org/trixie/systemd-container
[deb-dsa]: https://salsa.debian.org/security-tracker-team/security-tracker/-/raw/master/data/DSA/list
[deb-dsa-6581]: https://security-tracker.debian.org/tracker/DSA-6581-1
[deb-unbound]: https://security-tracker.debian.org/tracker/source-package/unbound
[deb-dnsmasq]: https://security-tracker.debian.org/tracker/source-package/dnsmasq
[deb-cloud]: https://cloud.debian.org/images/cloud/trixie/latest/
[cve-93007]: https://cveawg.mitre.org/api/cve/CVE-2026-93007
[sd-sysupdate]: https://www.freedesktop.org/software/systemd/man/latest/systemd-sysupdate.html
[sd-sysupdate-d]: https://www.freedesktop.org/software/systemd/man/latest/sysupdate.d.html
[sd-boot-assess]: https://systemd.io/AUTOMATIC_BOOT_ASSESSMENT/
[mkosi]: https://github.com/systemd/mkosi
[mkosi-man]: https://github.com/systemd/mkosi/blob/main/mkosi/resources/man/mkosi.1.md
[alp-releases]: https://alpinelinux.org/releases/
[alp-releases-json]: https://alpinelinux.org/releases.json
[alp-about]: https://alpinelinux.org/about/
[alp-diskless]: https://wiki.alpinelinux.org/wiki/Diskless_Mode
[alp-mkimage]: https://wiki.alpinelinux.org/wiki/How_to_make_a_custom_ISO_image_with_mkimage
[alp-make-vm]: https://github.com/alpinelinux/alpine-make-vm-image
[alp-index]: https://dl-cdn.alpinelinux.org/alpine/v3.24/main/x86_64/APKINDEX.tar.gz
[alp-secdb]: https://secdb.alpinelinux.org/v3.24/main.json
[alp-unbound]: https://gitlab.alpinelinux.org/alpine/aports/-/blob/3.24-stable/main/unbound/APKBUILD
[alp-iso]: https://dl-cdn.alpinelinux.org/alpine/v3.24/releases/x86_64/
[alp-aarch64]: https://dl-cdn.alpinelinux.org/alpine/v3.24/releases/aarch64/
[nix-2605]: https://nixos.org/blog/announcements/2026/nixos-2605/
[nix-manual]: https://nixos.org/manual/nixos/stable/
[nix-options]: https://nixos.org/manual/nixos/stable/options
[nix-iso]: https://releases.nixos.org/nixos/26.05/nixos-26.05.13627.c56a87d8e41c/nixos-minimal-26.05.13627.c56a87d8e41c-x86_64-linux.iso
[nix-pkgs]: https://github.com/NixOS/nixpkgs/tree/nixos-26.05/pkgs/by-name
[nix-unbound-commits]: https://github.com/NixOS/nixpkgs/commits/release-26.05/pkgs/by-name/un/unbound/package.nix
[bootc-home]: https://bootc-dev.github.io/bootc/
[bootc-rollback]: https://bootc-dev.github.io/bootc/man/bootc-rollback.8.html
[bootc-offline]: https://bootc-dev.github.io/bootc/bootc-registries-and-offline.7.html
[bootc-fs]: https://bootc-dev.github.io/bootc/bootc-filesystem.7.html
[bootc-runtime]: https://bootc-dev.github.io/bootc/building/bootc-container-runtime.7.html
[bootc-bootfail]: https://bootc-dev.github.io/bootc/bootc-boot-failure-detection.7.html
[greenboot-rs]: https://github.com/fedora-iot/greenboot-rs
[greenboot-217]: https://github.com/fedora-iot/greenboot-rs/issues/217
[fed-autoupdates]: https://docs.fedoraproject.org/en-US/bootc/auto-updates/
[fed-bootloader]: https://docs.fedoraproject.org/en-US/bootc/bootloader-updates/
[fed-base]: https://docs.fedoraproject.org/en-US/bootc/base-images/
[fed-scratch]: https://docs.fedoraproject.org/en-US/bootc/building-from-scratch/
[fed-qemu]: https://docs.fedoraproject.org/en-US/bootc/qemu-and-libvirt/
[fed-countme]: https://docs.fedoraproject.org/en-US/bootc/counting/
[fed-lifecycle]: https://docs.fedoraproject.org/en-US/releases/lifecycle/
[fed-bodhi-rel]: https://bodhi.fedoraproject.org/releases/
[fed-bodhi-unbound]: https://bodhi.fedoraproject.org/updates/?packages=unbound
[fed-mdapi]: https://mdapi.fedoraproject.org/f45/pkg/unbound
[cs-download]: https://www.centos.org/download/
[cs-appstream]: https://mirror.stream.centos.org/10-stream/AppStream/x86_64/os/Packages/
[cs-baseos]: https://mirror.stream.centos.org/10-stream/BaseOS/x86_64/os/Packages/
[microos]: https://microos.opensuse.org/
[get-microos]: https://get.opensuse.org/microos/
[microos-appl]: https://download.opensuse.org/tumbleweed/appliances/
[tu-readme]: https://github.com/openSUSE/transactional-update
[hc-readme]: https://github.com/openSUSE/health-checker
[leap-161]: https://news.opensuse.org/2026/11/03/leap-unites-traditional-and-immutable/
[leap-rn]: https://doc.opensuse.org/release-notes/x86_64/openSUSE/Leap/16.1/html/release-notes-leap-161/
[leap-repo]: https://download.opensuse.org/distribution/leap/16.1/repo/oss/x86_64/
[tw-repo]: https://download.opensuse.org/tumbleweed/repo/oss/x86_64/
[kiwi]: https://osinside.github.io/kiwi/overview.html
[uc-rn]: https://documentation.ubuntu.com/core/reference/release-notes/
[uc-support]: https://documentation.ubuntu.com/core/reference/support-duration/
[uc-inside]: https://documentation.ubuntu.com/core/explanation/core-elements/inside-ubuntu-core/
[uc-snaps]: https://documentation.ubuntu.com/core/explanation/core-elements/snaps-in-ubuntu-core/
[uc-refresh]: https://documentation.ubuntu.com/core/explanation/refresh-control/
[uc-store]: https://documentation.ubuntu.com/core/explanation/stores/dedicated-snap-store/
[uc-custom]: https://documentation.ubuntu.com/core/how-to-guides/image-creation/add-custom-snaps/
[uc-qemu]: https://documentation.ubuntu.com/core/how-to-guides/manage-ubuntu-core/test-on-qemu/
[uc-cdimage]: https://cdimage.ubuntu.com/ubuntu-core/26/stable/current/
[snap-tx]: https://snapcraft.io/docs/explanation/how-snaps-work/transactional-updates/
[snap-fw]: https://snapcraft.io/docs/reference/interfaces/firewall-control-interface/
[snap-net]: https://snapcraft.io/docs/reference/interfaces/network-control-interface/
[snap-api]: https://api.snapcraft.io/docs/info.html
[br-download]: https://buildroot.org/download.html
[br-manual]: https://buildroot.org/downloads/manual/manual.html
[br-tree]: https://gitlab.com/buildroot.org/buildroot/-/tree/master/package
[br-pkg]: https://gitlab.com/buildroot.org/buildroot/-/tree/2025.02.x/package
[br-unbound]: https://gitlab.com/buildroot.org/buildroot/-/commits/2025.02.x/package/unbound
[yocto-releases]: https://www.yoctoproject.org/development/releases/
[yocto-test]: https://docs.yoctoproject.org/test-manual/runtime-testing.html
[yocto-vuln]: https://docs.yoctoproject.org/security-manual/vulnerabilities.html
[yocto-ro]: https://docs.yoctoproject.org/security-manual/read-only-rootfs.html
[yocto-unbound]: https://github.com/openembedded/meta-openembedded/blob/wrynose/meta-networking/recipes-support/unbound/unbound_1.24.2.bb
[metaoe-tree]: https://github.com/openembedded/meta-openembedded/tree/wrynose
[oecore-tree]: https://github.com/openembedded/openembedded-core/tree/wrynose
[owrt-sec]: https://openwrt.org/docs/guide-developer/security
[owrt-x86]: https://openwrt.org/docs/guide-user/installation/openwrt_x86
[owrt-sysupgrade]: https://openwrt.org/docs/guide-user/installation/generic.sysupgrade
[owrt-procd]: https://openwrt.org/docs/techref/procd
[owrt-dl]: https://downloads.openwrt.org/releases/25.12.6/targets/x86/64/
[owrt-bcm27xx]: https://downloads.openwrt.org/releases/25.12.6/targets/bcm27xx/
[owrt-core]: https://github.com/openwrt/openwrt/tree/openwrt-25.12/package/network
[owrt-feed]: https://github.com/openwrt/packages/tree/openwrt-25.12/net
[owrt-rust]: https://github.com/openwrt/packages/blob/openwrt-25.12/lang/rust/Makefile
[owrt-unbound-commits]: https://github.com/openwrt/packages/commits/openwrt-25.12/net/unbound
[owrt-dnsmasq-commits]: https://github.com/openwrt/openwrt/commits/openwrt-25.12/package/network/services/dnsmasq
[isc-download]: https://www.isc.org/download/
[unbound-rel]: https://github.com/NLnetLabs/unbound/releases/tag/release-1.26.2
[up-nft]: https://www.netfilter.org/projects/nftables/downloads.html
[up-dnsmasq]: https://thekelleys.org.uk/dnsmasq/
[up-hostapd]: https://w1.fi/releases/
[up-wg]: https://git.zx2c4.com/wireguard-tools/refs/tags
[up-fr]: https://github.com/FreeRADIUS/freeradius-server/releases/tag/release_3_2_10
[up-chrony]: https://chrony-project.org/news.html

| Label | URL |
|---|---|
| deb-releases | https://www.debian.org/releases/ |
| deb-lts | https://wiki.debian.org/LTS |
| deb-rn-limits | https://www.debian.org/releases/trixie/release-notes/issues.en.html |
| deb-madison | https://qa.debian.org/madison.php (trixie, trixie-security, trixie-backports, forky) |
| deb-madison-tools | https://qa.debian.org/madison.php (mkosi, rauc, systemd-repart) |
| deb-sysupdate-pkg | https://packages.debian.org/trixie/systemd-container |
| deb-dsa | https://salsa.debian.org/security-tracker-team/security-tracker/-/raw/master/data/DSA/list |
| deb-dsa-6581 | https://security-tracker.debian.org/tracker/DSA-6581-1 |
| deb-unbound | https://security-tracker.debian.org/tracker/source-package/unbound |
| deb-dnsmasq | https://security-tracker.debian.org/tracker/source-package/dnsmasq |
| deb-cloud | https://cloud.debian.org/images/cloud/trixie/latest/ |
| cve-93007 | https://cveawg.mitre.org/api/cve/CVE-2026-93007 |
| sd-sysupdate | https://www.freedesktop.org/software/systemd/man/latest/systemd-sysupdate.html |
| sd-sysupdate-d | https://www.freedesktop.org/software/systemd/man/latest/sysupdate.d.html |
| sd-boot-assess | https://systemd.io/AUTOMATIC_BOOT_ASSESSMENT/ |
| mkosi, mkosi-man | https://github.com/systemd/mkosi |
| alp-releases, alp-releases-json | https://alpinelinux.org/releases/ |
| alp-about | https://alpinelinux.org/about/ |
| alp-diskless | https://wiki.alpinelinux.org/wiki/Diskless_Mode |
| alp-mkimage | https://wiki.alpinelinux.org/wiki/How_to_make_a_custom_ISO_image_with_mkimage |
| alp-make-vm | https://github.com/alpinelinux/alpine-make-vm-image |
| alp-index | https://dl-cdn.alpinelinux.org/alpine/v3.24/main/x86_64/APKINDEX.tar.gz |
| alp-secdb | https://secdb.alpinelinux.org/v3.24/main.json |
| alp-unbound | https://gitlab.alpinelinux.org/alpine/aports/-/blob/3.24-stable/main/unbound/APKBUILD |
| alp-iso, alp-aarch64 | https://dl-cdn.alpinelinux.org/alpine/v3.24/releases/ |
| nix-2605 | https://nixos.org/blog/announcements/2026/nixos-2605/ |
| nix-manual, nix-options | https://nixos.org/manual/nixos/stable/ |
| nix-iso | https://releases.nixos.org/nixos/26.05/ (26.05 minimal ISO, 1,746,124,800 bytes) |
| nix-pkgs, nix-unbound-commits | https://github.com/NixOS/nixpkgs/tree/nixos-26.05 |
| bootc-* | https://bootc-dev.github.io/bootc/ |
| greenboot-rs, greenboot-217 | https://github.com/fedora-iot/greenboot-rs |
| fed-* (bootc docs) | https://docs.fedoraproject.org/en-US/bootc/ |
| fed-lifecycle | https://docs.fedoraproject.org/en-US/releases/lifecycle/ |
| fed-bodhi-rel, fed-bodhi-unbound | https://bodhi.fedoraproject.org/ |
| fed-mdapi | https://mdapi.fedoraproject.org/ |
| cs-download | https://www.centos.org/download/ |
| cs-appstream, cs-baseos | https://mirror.stream.centos.org/10-stream/ |
| microos, get-microos, microos-appl | https://microos.opensuse.org/ |
| tu-readme | https://github.com/openSUSE/transactional-update |
| hc-readme | https://github.com/openSUSE/health-checker |
| leap-161 | https://news.opensuse.org/2026/11/03/leap-unites-traditional-and-immutable/ |
| leap-rn | https://doc.opensuse.org/release-notes/x86_64/openSUSE/Leap/16.1/html/release-notes-leap-161/ |
| leap-repo, tw-repo | https://download.opensuse.org/ |
| kiwi | https://osinside.github.io/kiwi/overview.html |
| uc-* | https://documentation.ubuntu.com/core/ |
| uc-cdimage | https://cdimage.ubuntu.com/ubuntu-core/26/stable/current/ |
| snap-tx, snap-fw, snap-net | https://snapcraft.io/docs/ |
| snap-api | https://api.snapcraft.io/docs/info.html (queried `v2/snaps/info/<name>` with `Snap-Device-Series: 16`) |
| br-download | https://buildroot.org/download.html |
| br-manual | https://buildroot.org/downloads/manual/manual.html |
| br-tree, br-pkg, br-unbound | https://gitlab.com/buildroot.org/buildroot |
| yocto-releases | https://www.yoctoproject.org/development/releases/ |
| yocto-test, yocto-vuln, yocto-ro | https://docs.yoctoproject.org/ |
| yocto-unbound, metaoe-tree | https://github.com/openembedded/meta-openembedded/tree/wrynose |
| oecore-tree | https://github.com/openembedded/openembedded-core/tree/wrynose |
| owrt-sec | https://openwrt.org/docs/guide-developer/security |
| owrt-x86 | https://openwrt.org/docs/guide-user/installation/openwrt_x86 |
| owrt-sysupgrade | https://openwrt.org/docs/guide-user/installation/generic.sysupgrade |
| owrt-procd | https://openwrt.org/docs/techref/procd |
| owrt-dl, owrt-bcm27xx | https://downloads.openwrt.org/releases/25.12.6/targets/ |
| owrt-core, owrt-feed, owrt-rust, owrt-*-commits | https://github.com/openwrt/openwrt, https://github.com/openwrt/packages (branch `openwrt-25.12`) |
| isc-download | https://www.isc.org/download/ |
| unbound-rel | https://github.com/NLnetLabs/unbound/releases/tag/release-1.26.2 |
| up-nft | https://www.netfilter.org/projects/nftables/downloads.html |
| up-dnsmasq | https://thekelleys.org.uk/dnsmasq/ |
| up-hostapd | https://w1.fi/releases/ |
| up-wg | https://git.zx2c4.com/wireguard-tools/refs/tags |
| up-fr | https://github.com/FreeRADIUS/freeradius-server/releases/tag/release_3_2_10 |
| up-chrony | https://chrony-project.org/news.html |
