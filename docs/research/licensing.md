# Licensing Wrenway: free for households, paid for business

Researched 2026-12-21. This is research, not legal advice: a lawyer should read the chosen text against these goals before the repository goes public.

**Recommendation.** License Wrenway's own code under [PolyForm Noncommercial 1.0.0](https://polyformproject.org/licenses/noncommercial/1.0.0) (SPDX `PolyForm-Noncommercial-1.0.0`). Add a `COMMERCIAL.md` that sells commercial licenses, and keep the name "Wrenway" as a trademark that no code license grants. Until a contributor agreement exists, take no outside code. It is the best-known standard noncommercial software license and has a stable SPDX identifier. It grants a patent license. Its text is short and plain. Because the owner is the only copyright holder, the owner can sell other terms and relicense later. It has one gap to settle with a lawyer: version 1.0.0 doesn't clearly stop a business from *redistributing* unchanged copies (see [the gap](#the-gap-in-polyform-noncommercial-100)). Nothing in the Debian image or among Wrenway's dependencies forces Wrenway itself under the GPL. The image does carry GPL obligations of its own: every release must ship or offer the corresponding source of the GPL packages in it.

## What the owner wants, and what that rules out

- Anyone may download, install and run it free for a household's own router.
- No one may bundle it with hardware they sell, or use it commercially in any other way, without a paid license.
- Outside contributions are refused until a contributor agreement exists.
- The owner keeps the right to relicense.

A license with these terms isn't "open source" in the OSI sense. The [Open Source Definition](https://opensource.org/osd) says a license "shall not restrict any party from selling or giving away the software" (criterion 1) and "must not restrict anyone from making use of the program in a specific field of endeavor" (criterion 6). The [Debian Free Software Guidelines](https://www.debian.org/social_contract) say the same (DFSG 1 and 6), so Wrenway could never be packaged in Debian's main archive. The accurate word is **source-available**. `README.md` ("An open-source management system"), `AGENTS.md` and `docs/blueprint.md` (which still says "the license (probably Apache-2.0)") need new wording. Decide before the first public push: anything once released under Apache-2.0 stays available under it.

## Candidate licenses

None of these is OSI-approved. The [SPDX license list](https://spdx.org/licenses/) marks every one with an SPDX identifier `isOsiApproved: false`.

| License | Household use | Blocks commercial bundling? | Blocks other commercial use? | Owner can sell other terms? | SPDX id | Known? |
|---|---|---|---|---|---|---|
| PolyForm Noncommercial 1.0.0 | yes | use: yes; redistribution: unclear | yes | yes | `PolyForm-Noncommercial-1.0.0` | widely used, standard |
| PolyForm Small Business 1.0.0 | yes | no for firms under 100 people and USD 1M revenue | only for larger firms | yes | `PolyForm-Small-Business-1.0.0` | standard |
| PolyForm Perimeter / Shield 1.0.0 | yes | only a competing product | no | yes | none | niche |
| Business Source License 1.1 | only with an Additional Use Grant | until the Change Date | until the Change Date | yes | `BUSL-1.1` | well known |
| Functional Source License 1.1 | yes | yes ("Competing Use"), for 2 years | no (internal business use allowed) | yes | `FSL-1.1-ALv2`, `FSL-1.1-MIT` | well known in SaaS |
| Elastic License 2.0 | yes | no | no (only managed service and key bypass) | yes | `Elastic-2.0` | well known |
| Apache-2.0 + Commons Clause | yes | yes, if "value derives substantially" from it | no (only selling) | yes | none (no combined id) | well known, criticised |
| Prosperity 3.0.0 | yes | yes, after a 30-day trial | yes, after a 30-day trial | yes | none | niche |
| AGPL-3.0 or GPL + commercial (dual) | yes | no: copyleft only makes the vendor publish source | no | yes, with a CLA | `AGPL-3.0-only` | very well known |

### PolyForm Noncommercial 1.0.0

[Text](https://polyformproject.org/licenses/noncommercial/1.0.0) ([SPDX copy](https://spdx.org/licenses/PolyForm-Noncommercial-1.0.0.html)). It grants copyright, change and patent licenses "for any permitted purpose". "Any noncommercial purpose is a permitted purpose", and "Personal Uses" names "private entertainment, hobby projects, amateur pursuits ... without any anticipated commercial application". A household running its own router fits. "Noncommercial Organizations" also lets charities, schools, public research, public safety and health organisations and government institutions use it "regardless of the source of funding". A school or a municipality could run it free. That may be more than the owner wants (an open question below).

- **Commercial licensing:** "No Other Rights" says the terms don't "prevent the licensor from granting licenses to anyone else". The license also doesn't allow sublicensing, so only the owner can sell commercial terms.
- **Notices:** a recipient must get the terms or their URL, plus every line beginning `Required Notice:`. A copyright line and a pointer to commercial licensing can be added this way without changing the license text.
- **Patents:** there is a patent grant. It ends for anyone who claims the software infringes a patent ("Patent Defense").
- **Violations:** a violator keeps the license by complying within 32 days of written notice, the first time.
- **Trademark:** the terms "do not imply any other licenses". No trademark license is granted.
- **Contributions:** the license says nothing about them. Without an agreement, a contributor's code would come in under PolyForm Noncommercial too. The owner could then not sell it commercially (see [Contributions](#contributions)).
- **Name:** PolyForm Project registered `POLYFORM` as a trademark ([repository README](https://github.com/polyformproject/polyform-licenses#trademark)). A changed text must not be called PolyForm.

#### The gap in PolyForm Noncommercial 1.0.0

Its "Distribution License" grants "an additional copyright license to distribute copies of the software" and, unlike the copyright and change licenses, doesn't repeat "for any permitted purpose". [Issue #87 on the license's repository](https://github.com/polyformproject/polyform-licenses/issues/87) asks exactly this: may unchanged copies be distributed commercially? No maintainer has answered it. A third-party reply reads it as allowing someone to "re-distribute the software and even charge for it".

For Wrenway, that means a hardware seller could argue that putting the unchanged image on boxes it sells is distribution, which this grant allows. On this reading, each buyer's own use is a household's noncommercial use and is permitted too. The owner's counter-reading: the seller copies the image onto every box for a commercial purpose, and the copyright license is limited to permitted purposes. A court would decide. The license's authors are closing the gap. The draft [PolyForm Noncommercial 2.0.0-pre.1](https://writing.kemitchell.com/2025/11/04/PolyForm-Noncommercial-2.0.0-pre.1) allows sharing copies and changes "only for noncommercial uses". But the newest draft, [pre.3](https://writing.kemitchell.com/2026/09/12/PolyForm-Licenses-2.0.0-pre.3) (2026-09-12), says "Please do *not* adopt these prereleases for published software".

Ways to handle the gap:

1. Use 1.0.0 now, state the owner's reading in `COMMERCIAL.md` ("selling or giving away the software with hardware, or as part of a paid product or service, needs a commercial license"), and relicense later versions under 2.0.0 once it is final. A statement outside the license can show intent but can't narrow what the license grants. The trademark (below) still stops a seller from calling its product Wrenway.
2. Have a lawyer write a one-line additional restriction. Then the result is no longer a standard license, and it must drop the PolyForm name.
3. Take Prosperity 3.0.0, whose "Purpose" is to "use and share this software for noncommercial purposes" (below).

No code license can stop a seller who ships plain hardware and tells buyers to download Wrenway themselves: the seller makes no copy. Only the trademark and false-endorsement law reach that seller's marketing.

### PolyForm Small Business, Perimeter and Shield

[PolyForm's list](https://polyformproject.org/licenses): Small Business is identical to Noncommercial except that the permitted purpose is use "for the benefit of your company if your company has fewer than 100 total individuals ... and less than 1,000,000 USD (2019) total revenue" ([SPDX text](https://spdx.org/licenses/PolyForm-Small-Business-1.0.0.html)). A small hardware seller could then bundle Wrenway free. Perimeter permits any use except competing with the software. [Shield](https://polyformproject.org/licenses/shield/1.0.0) permits "any purpose ... except for providing any product that competes with the software or any product the licensor ... provides using the software". Both allow ordinary commercial use, such as a business running Wrenway on its office router. Neither fits, unless the owner decides that only competing products should pay.

### Business Source License 1.1

[Text](https://spdx.org/licenses/BUSL-1.1.html). It grants the right "to copy, modify, create derivative works, redistribute, and make non-production use". A household router is production use, so households need an "Additional Use Grant", such as "production use by a natural person for their own household's network". Redistribution is granted without a purpose limit, so the same bundling gap exists here. Each version becomes available under the "Change License" on its Change Date or at the latest on "the fourth anniversary of the first publicly available distribution of a specific version". By the "Covenants of Licensor", the Change License must be GPL-2.0-or-later or GPL-compatible. Every Wrenway version would therefore become free for commercial bundling within four years. The text may not be modified except for those parameters, and "Business Source License" is a trademark of the company that wrote it. Choose BSL only if the owner *wants* old versions to become open source.

### Functional Source License 1.1

[Text](https://fsl.software/FSL-1.1-ALv2.template.md). It permits every purpose except a "Competing Use": "making the Software available to others in a commercial product or service that ... offers the same or substantially similar functionality as the Software". A router sold with Wrenway on it would be a competing use. "Your internal use and access" is expressly permitted, though, so a business may run it free. Each version becomes Apache-2.0 (or MIT) on "the second anniversary". It grants a patent license and excludes trademarks. It is designed for SaaS companies ([fsl.software](https://fsl.software/)). It fits less well than PolyForm Noncommercial: it allows business use and opens every version after two years.

### Elastic License 2.0

[Text](https://www.elastic.co/licensing/elastic-license). It has three limitations: no hosted or managed service, no bypassing license keys, and no removing the licensor's notices. Otherwise it allows commercial use, distribution and bundling with hardware. It doesn't meet the owner's goals.

### Commons Clause on top of Apache-2.0 or MIT

[Text](https://commonsclause.com/). It removes the right to "Sell", defined as providing to third parties "for a fee or other consideration (including ... hosting or consulting/support services ...)" a product or service "whose value derives, entirely or substantially, from the functionality of the Software". It addresses selling directly, unlike PolyForm 1.0.0. A router sold with Wrenway would be caught, unless the seller argues its value is mostly the hardware. But it allows all other commercial use, such as an office router or consulting. It has no SPDX identifier for the combination. Its own FAQ says it is best not to call the result "open source". It needs the attribution notice in every license notice.

### Prosperity Public License 3.0.0

[Text](https://prosperitylicense.com/versions/3.0.0.html). Its "Purpose" is to "use and share this software for noncommercial purposes for free and to try this software for commercial purposes for thirty days". It closes the sharing gap in purpose, but its operative rule speaks of "use", which it doesn't define. A 30-day commercial trial lets a hardware maker test compatibility, which may be welcome. Its "Contributions Back" section explicitly lets businesses contribute under a permissive license without that counting as commercial use. It states "The contributor can't revoke this license", and its patent "Defense" rule is broader than PolyForm's. It has no SPDX identifier, so Cargo needs `license-file`, and it is far less known than PolyForm.

### Dual licensing: AGPL-3.0 (or GPL) plus a commercial license

The copyright holder may license its own code under several licenses at once. Copyleft doesn't forbid commercial bundling, though: a router seller may ship AGPL software as long as it publishes the source ([AGPL-3.0 section 13](https://spdx.org/licenses/AGPL-3.0-only.html) adds source for those who use a modified version over a network). Router sellers already ship GPL firmware routinely, so copyleft would deter few of them. Its strengths are that it is OSI open source and well understood. Its weakness is that it gives the owner no cut from sellers willing to publish their source. It doesn't meet "nobody may bundle it without paying".

### "Noncommercial" is a vague word

Creative Commons' study [Defining Noncommercial](https://wiki.creativecommons.org/Defining_Noncommercial) (2009) found "more uncertainty than clarity around whether specific uses of online content are commercial or noncommercial". The exceptions are clear cases like earning money or advertising, and personal or private use by individuals. A household's own router sits in the clear part. The grey cases for Wrenway:

- a household member's home business on the same network;
- a landlord or holiday rental running it for guests;
- an IT consultant installing it free for a friend, or for a fee;
- a school, charity or municipality, which PolyForm Noncommercial explicitly permits.

`COMMERCIAL.md` should give the owner's answers as examples. They help readers even though they can't change the license.

## The firmware image: GPL and everything else in it

### Wrenway's own code is a separate work

The GPL covers works "based on the Program". [GPL-2.0](https://www.gnu.org/licenses/old-licenses/gpl-2.0.html) section 2: "mere aggregation of another work not based on the Program with the Program ... on a volume of a storage or distribution medium does not bring the other work under the scope of this License". [GPL-3.0](https://spdx.org/licenses/GPL-3.0-only.html) section 5 says the same of an "aggregate". The FSF's [GPL FAQ](https://www.gnu.org/licenses/gpl-faq.html#MereAggregation) gives its line between two programs and one: "pipes, sockets and command-line arguments are communication mechanisms normally used between two separate programs", while being "linked together in a shared address space" almost surely makes one program. Exchanging "complex internal data structures" could too.

Wrenway on the Debian image is on the separate side throughout:

- **The kernel.** The Linux kernel's [`Linux-syscall-note`](https://github.com/torvalds/linux/blob/master/LICENSES/exceptions/Linux-syscall-note) says its copyright "does *not* cover user programs that use kernel services by normal system calls". The HAL's packet filters are classic BPF (`crates/debian-hal/src/bpf.rs`), not eBPF programs that declare a license to the kernel.
- **The daemons.** The HAL drives nftables, dnsmasq, hostapd, unbound and FreeRADIUS (`image/mkosi.conf.d/packages.conf`) by running them, writing their configuration and reading their output. It doesn't link them.
- **Linked libraries.** The binaries link only `libc`, `libm` and `libgcc_s` dynamically (`ldd` on the built `wrenway-*` binaries). glibc is LGPL-2.1-or-later and `libgcc_s` is under the GCC Runtime Library Exception, and neither extends to the program. SQLite is compiled in through `libsqlite3-sys` (MIT, SQLite itself public domain), and `ring` is Apache-2.0 AND ISC. The SSH client is `russh` (Apache-2.0).
- **OpenWrt devices.** The `openwrt` driver reaches OpenWrt devices over JSON-RPC on HTTP to ubus (`crates/drivers/openwrt/src/ubus.rs`) and over SSH. That is network communication between separate machines. `guard.sh`, which Wrenway puts on an OpenWrt switch, is Wrenway's own script calling `uci` and `nft` as programs.

The FSF's aggregate rule has one condition: "you cannot release the aggregate under a license that prohibits users from exercising rights that each program's individual license would grant them" ([FAQ](https://www.gnu.org/licenses/gpl-faq.html#MereAggregation)). The image as a whole must therefore never be offered "under PolyForm Noncommercial". The license notice must say that PolyForm covers Wrenway's own code, and that every other component in the image stays under its own license, free for commercial use where that license allows it. The FAQ also says the free and nonfree parts must not be described as "part of" one system in a way that hides the GPL parts' status ([GPLInProprietarySystem](https://www.gnu.org/licenses/gpl-faq.html#GPLInProprietarySystem)).

### What a released image owes for its GPL parts

The image carries GPL-2.0 software (the kernel, dnsmasq) and GPL-3.0-or-later software (Debian's `coreutils`, for example: [its copyright file](https://sources.debian.org/data/main/c/coreutils/9.7-3/debian/copyright) says `License: GPL-3+`). Whoever distributes the image distributes their binaries and owes their source:

- **GPL-2.0 section 3:** accompany the binary with the source, or with "a written offer, valid for at least three years". If the binary is offered "from a designated place", "offering equivalent access to copy the source code from the same place counts as distribution of the source code". Option (c), passing on someone else's offer, is "allowed only for noncommercial distribution". Debian's own archive doesn't relieve the image's distributor: "if you distribute binaries, you must distribute the complete corresponding source code too" ([FAQ](https://www.gnu.org/licenses/gpl-faq.html#UnchangedJustBinary)).
- **GPL-3.0 section 6(d):** source may sit on a different server "provided you maintain clear directions next to the object code" and keep it available "for as long as needed" ([FAQ](https://www.gnu.org/licenses/gpl-faq.html#SourceAndBinaryOnDifferentSites)).
- **The simplest compliant practice:** publish next to each release the exact Debian source packages of every GPL and LGPL package in that image, at the versions the image holds. For the Pi 5, add Raspberry Pi's kernel source too, since its kernel comes from Raspberry Pi's archive (ADR 0013). Keep them as long as the release is offered. Debian's [derivatives guidelines](https://wiki.debian.org/Derivatives/Guidelines) advise running a mirror "to ensure source and binary availability".
- **License texts:** the image keeps every package's `/usr/share/doc/*/copyright`. `WithDocs=no` in `image/mkosi.conf` drops documentation, but [mkosi's apt installer](https://github.com/systemd/mkosi/blob/main/mkosi/installer/apt.py) adds `--path-include=/usr/share/doc/*/copyright`. Firmware blobs from `non-free-firmware` (`firmware-realtek`, `firmware-brcm80211`) carry their own redistribution terms in those files.
- **GPL-3.0 "Installation Information":** this applies only if the owner or a licensee sells *boxes* with Wrenway installed. Section 6 defines a "User Product" as "normally used for personal, family, or household purposes", which a home router is. Conveying GPL-3.0 object code in one must come with "any methods, procedures, authorization keys, or other information required to install and execute modified versions". Today an owner can install a modified image from a stick or a freshly flashed card. Once Secure Boot or signed-only installation arrives (blueprint), a box sold with those locks must still give its buyer a way in. Debian's GPL-3.0 packages are what trigger this, not Wrenway.
- **Name:** the guidelines say "Derivative distributions must not be named *Debian*". "Wrenway, built on Debian" is a reference, not a name.

### OpenWrt

OpenWrt's repository says "OpenWrt is provided under: SPDX-License-Identifier: GPL-2.0-only ... In addition, other licenses may also apply" ([`COPYING`](https://github.com/openwrt/openwrt/blob/main/COPYING)). Each package declares its own `PKG_LICENSE`, for example ubus and uci `LGPL-2.1`, dnsmasq, busybox and netifd `GPL-2.0`, rpcd `ISC`, hostapd `BSD-3-Clause`. The packages feed's [`LICENSE`](https://github.com/openwrt/packages/blob/master/LICENSE) is GPL-2.0, which covers the feed's build recipes, not the software they build. openwrt.org refused automated reads, so its license page isn't quoted here.

- **Managing OpenWrt devices (today):** this places no license obligation on Wrenway. It talks to them over the network, and it distributes no OpenWrt binary. The lab's and behaviour suite's OpenWrt containers are test tools that never ship.
- **A future Wrenway package for OpenWrt:** Wrenway would be its own program on OpenWrt. If it links musl (MIT) and libubox (ISC), it stays separate. Linking libubus or libuci (LGPL-2.1) dynamically is allowed, while linking them statically would mean shipping objects users can relink. Speaking ubus's socket or JSON-RPC protocols, as the driver does now, avoids linking altogether. The packaging Makefile would be GPL-2.0 if it lived in OpenWrt's feed. The feed's [CONTRIBUTING.md](https://github.com/openwrt/packages/blob/master/CONTRIBUTING.md) asks only for a `PKG_LICENSE` tag. Whether its maintainers would accept a noncommercial package is untested, and a feed of the owner's own avoids the question.
- **A future image built on OpenWrt:** the same aggregate rules and source duty apply as for Debian. In GPL-2.0, "complete source code" includes "the scripts used to control compilation and installation of the executable". For the GPL components, that means OpenWrt's build tree, the `.config` and the feeds used. Wrenway's own code stays out of it, as long as it talks to OpenWrt's components over the interfaces above.
- **Name:** according to [OpenWrt's FAQ](https://openwrt.org/faq/general) (seen only as a search excerpt, since the site refused automated reads), OpenWrt is a registered trademark held by the Software Freedom Conservancy for the project. "Runs on OpenWrt" describes a fact, while a product name built on "OpenWrt" would need permission.

## Wrenway's own dependencies

### Rust

`cargo metadata` resolves 508 external crates for every target. `cargo tree -e normal --target x86_64-unknown-linux-gnu` for `wrenway-core` and `wrenway-debian-hal` covers what ships. Every crate is under a permissive license or offers one: MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unicode-3.0, Unlicense, BSL-1.0 (Boost) and CDLA-Permissive-2.0 (the data crate `webpki-root-certs`). Three crates mention a GPL family license, each as one choice of several:

| Crate | License | In the shipped tree? | Pick |
|---|---|---|---|
| `self_cell` 1.3.0 | `Apache-2.0 OR GPL-2.0-only` | yes, via `fluent-bundle` → `i18n-embed` | Apache-2.0 |
| `r-efi` 5.3.0, 6.0.0 | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | UEFI targets only | MIT |
| `ryu` 1.0.23 | `Apache-2.0 OR BSL-1.0` (Boost, not Business Source) | yes | either |

No crate is GPL-, AGPL- or LGPL-only, and none is MPL. No crate lacks a license. The workspace crates themselves declare no `license` yet.

One duty exists whatever license Wrenway takes. MIT and Apache-2.0 require their notices to travel with the binaries: MIT's "permission notice shall be included in all copies or substantial portions", and Apache-2.0 section 4 the license plus any `NOTICE` file. The web UI already writes `third-party-notices.txt` from what it bundles (`web/notices.ts`). The Rust binaries have no counterpart yet: the image carries no list of the crates compiled into them. A build step like `web/notices.ts` for the Rust side (`cargo-about` or a small xtask) closes this.

### npm

`pnpm licenses list --prod` in `web/` finds 7 packages that ship in the web UI, all MIT: `@tabler/icons`, `openapi-fetch`, `openapi-typescript-helpers`, `qrcode-generator`, `react`, `react-dom`, `scheduler`. All 209 packages including dev tools are MIT, Apache-2.0, ISC, BSD-2/3-Clause, BlueOak-1.0.0, `(MIT OR CC0-1.0)`, Python-2.0 (`argparse`) and CC-BY-4.0 (`caniuse-lite`, data), plus MPL-2.0 (`lightningcss`, the CSS compiler). These are build tools that aren't bundled: MPL-2.0's file-level copyleft and CC-BY's attribution don't reach the built UI. No copyleft package ships.

## Trademark: a separate lever

Every candidate license leaves trademarks out: BSL ("does not grant you any right in any trademark"), FSL ("you have no right ... to use our trademarks"), ELv2 ("subject to applicable law") and PolyForm ("These terms do not imply any other licenses"). A trademark on "Wrenway" therefore holds whatever happens to the code license. It holds even against a seller exploiting the PolyForm 1.0.0 gap, or one who ships bare hardware "for Wrenway". It holds against old versions too, should they ever be opened. Debian and OpenWrt both separate their code licenses from their names (above). The blueprint still lists "the final name" as undecided. The name should be settled, searched and registered before the public launch, since a public repository is when others first see it. Add a short trademark policy that lets households and press say "Wrenway" freely, lets unmodified official builds keep the name, and makes modified builds and commercial products ask first.

## Copyright: who can relicense

- **Today one person holds it.** Every one of the 1,006 commits on `development` (2026-12-21) has the same author. The owner can therefore license the code under PolyForm now, sell other terms, and relicense future versions. Relicensing changes the terms of later versions only: copies already published keep the terms they came with, as the Commons Clause FAQ notes of its own adoption ("only ... to future releases").
- **AI-written code.** 906 of those commits are co-authored by an AI assistant. The U.S. Copyright Office's [Copyright and Artificial Intelligence, Part 2: Copyrightability](https://www.copyright.gov/ai/Copyright-and-Artificial-Intelligence-Part-2-Copyrightability-Report.pdf) (2025-01-29) concludes that "Copyright does not extend to purely AI-generated material, or material where there is insufficient human control over the expressive elements". The same report finds that "the use of AI tools to assist rather than stand in for human creativity does not affect the availability of copyright protection", decided "case-by-case". Other jurisdictions are similar in spirit but untested. Any code license only reaches what copyright protects, so the trademark and the commercial relationship become stronger levers. A lawyer should weigh this for the owner's jurisdiction. The design records, issues and review trail in the repository document human direction.
- **No license file yet.** Until one is added, the code is all rights reserved. Making the repository public still lets GitHub users view and fork it within GitHub ([GitHub Terms of Service D.5](https://docs.github.com/en/site-policy/github-terms/github-terms-of-service)).

## Contributions

GitHub's Terms D.6: "Whenever you add Content to a repository containing notice of a license, you license that Content under the same terms" ("inbound=outbound"). A contribution to a PolyForm Noncommercial repository would therefore reach the owner only under noncommercial terms. The owner couldn't include it in a commercial license, nor relicense it, without the contributor's permission. Hence:

- **Now:** set the repository's pull requests to "Collaborators only" ([GitHub docs](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/enabling-features-for-your-repository/disabling-pull-requests); [changelog, 2026-02](https://github.blog/changelog/2026-02-13-new-repository-settings-for-configuring-pull-request-access/)). Optionally, restrict issue creation the same way ([changelog, 2026-06](https://github.blog/changelog/2026-06-29-restrict-issue-creation-to-collaborators-only/)). Add a `CONTRIBUTING.md` saying contributions aren't accepted yet, and that bug reports and ideas are welcome through whichever channel stays open.
- **Later:** a contributor license agreement, or a copyright assignment, that lets the owner relicense contributions, including commercially. A DCO sign-off is not enough, because it only certifies that the contributor may submit under the project's license.

## What to add to the repository

- **`LICENSE.md`:** PolyForm Noncommercial 1.0.0, unchanged, followed by the owner's `Required Notice:` lines. For example, `Required Notice: Copyright <year> <licensor>`, and `Required Notice: For commercial use, including selling or bundling with hardware, see COMMERCIAL.md`. Above the license, one sentence: these terms cover Wrenway's own code, and third-party components keep their own licenses (see `third-party-notices.txt` and the image's `/usr/share/doc/*/copyright`).
- **`COMMERCIAL.md`:** what needs a commercial license, each with an example. That covers selling or giving away Wrenway with hardware, preinstalling it for customers, running it in a business, and a managed service for clients. It also gives the owner's answers to the grey cases above, how to ask, and that commercial terms are by individual agreement.
- **`TRADEMARKS.md`** (or a section of `COMMERCIAL.md`): the name policy above.
- **`CONTRIBUTING.md`:** not accepting contributions yet, and why (the relicensing right).
- **`Cargo.toml`:** `license = "PolyForm-Noncommercial-1.0.0"` under `[workspace.package]`, and `license.workspace = true` in every crate. `license` and `license-file` are both [inheritable](https://doc.rust-lang.org/cargo/reference/workspaces.html). The identifier is on SPDX's list, which [Cargo's `license` field](https://doc.rust-lang.org/cargo/reference/manifest.html#the-license-and-license-file-fields) expects. `publish = false` already keeps the crates off crates.io.
- **`web/package.json`:** `"license": "PolyForm-Noncommercial-1.0.0"`.
- **`README.md`:** "source-available" instead of "open-source". One paragraph: free for a household's own router under PolyForm Noncommercial, commercial use needs a license (link `COMMERCIAL.md`), contributions not accepted yet. Also fix the line in `AGENTS.md` and the license line in `docs/blueprint.md`.
- **The web UI's about view** (optional): the license name and a link to the notices, so an owner on the box sees the terms.
- **Release duties** (whatever the license): Rust third-party notices in the image, next to the web UI's. Corresponding source for every GPL and LGPL package of each published image, kept available as long as the image is.
- **SPDX headers** (`// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0`) in source files are optional. They help when files are copied out of the repository.

## Open questions for the owner

1. **Who is the licensor?** A license and a copyright notice name a licensor, and a commercial license needs someone to sign and be paid. The repository's rule keeps the owner's identity out of it. Will the licensor be a company, or a project name backed by one, and what contact does `COMMERCIAL.md` give?
2. **The 1.0.0 gap.** Accept PolyForm Noncommercial 1.0.0 with the owner's reading stated in `COMMERCIAL.md`, and move to 2.0.0 when it is final? Or ask a lawyer for a one-line restriction (no longer "PolyForm"), or take Prosperity 3.0.0?
3. **Which uses are free?** A household member's home business on the household router, a holiday rental's guests, schools, charities and municipalities (PolyForm lets the last three in), and small businesses (PolyForm Small Business would let them in).
4. **Makers of switches and access points.** Should a hardware maker be able to develop and test a driver, plugin or HAL for its own products against Wrenway without paying? It needs commercial use of Wrenway to test. A free compatibility-testing grant, or Prosperity's 30-day trial, would cover it.
5. **Never open, or open later?** Should old versions ever become open source (BSL's or FSL's change date, or PolyForm Countdown)? Or does every version stay noncommercial?
6. **The name.** Settle, search and register "Wrenway" (or the final name) before the repository goes public. Add the trademark policy.
7. **Contributor agreement.** A CLA that grants relicensing, or a full assignment? It comes later, before pull requests open.
8. **Selling boxes.** If the owner, or a licensee, ever sells hardware with Wrenway installed, GPL-3.0's Installation Information applies to Debian's GPL-3.0 packages. Plan Secure Boot and signed-only installation so a buyer can still install a modified image.
9. **A lawyer's review** of the chosen text against these goals, in the owner's jurisdiction. That includes how far copyright reaches in AI-assisted code.
