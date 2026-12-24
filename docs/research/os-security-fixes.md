# A security fix in the operating system reaches every router by itself

Research for [#415](https://github.com/aquamoth/wrenway/issues/415), done 2026-12-24 on `main` at `8d5f7119`. Nothing was changed, published or tagged.

## The answer

Once a day, a workflow looks at the newest published version in each ring: Stable, Nightly and Canary. Where a security fix is waiting, it builds **that version's own commit** again, so only the fix is new, and adds the image **to that same GitHub release** as `0.1.9.1`. That is three new versions a day at most. Every router with automatic updates on takes its ring's the next night. It is signed, tried and fallen back from as any other.

Three things in the repository stand in the way today:

1. **No published image says what is in it.** mkosi writes a manifest, and it is thrown away with the runner.
2. **The Raspberry Pi's kernel is pinned to one exact version,** so a rebuild never brings a kernel fix there. The pin goes.
3. **The only stable release, 0.1.0, can't take part.** It was made before routers updated themselves ([#399](https://github.com/aquamoth/wrenway/issues/399)) and in the old file format. This starts with the first release tagged after it is built.

## What the owner decided (2026-12-24)

- A security patch from Debian is taken as safe, and installed as soon as possible. No limit on how often.
- The check runs once a day. Only the newest version in each ring is supported.
- Raspberry Pi's kernel isn't pinned: it is patched by itself, as the rest is.
- Dependabot's alerts and security updates are turned on, once there is a way to handle them that asks nothing of the owner.
- The three crates with fixes waiting are left as they are, to prove the pipeline with.

## What was checked

| Check | Result |
| --- | --- |
| Packages of 0.1.0 (21 Dec) and of `0.1.21-canary` (24 Dec), read from their build logs, against each other | Identical: 217 on x86-64, 214 on the Pi, the initrd's included |
| `0.1.21-canary` against `trixie-security`, 24 Dec | **Nothing waiting** on either platform |
| A shipped x86-64 image built locally on 1 Dec, against the same | **15 packages behind**: the kernel, OpenSSL, Unbound, glibc, D-Bus and shadow |
| A debug image built locally on 7 Dec | 14 behind |
| Debian's advisories (DSAs) for packages in the x86-64 image, the last six months | **45, on 37 different days** |
| The same since trixie came out, 9 Aug 2025 | 72 on 63 days; 25 of them the kernel, 7 OpenSSL, 5 Unbound |
| The Pi, without its kernel, the last six months | 31 on 28 days |
| When GitHub started the nightly build, due 03:17 UTC | 10:15, 10:02 and 10:24 UTC: about seven hours late each time |

Not checked: the packages were read from build logs, not from the published image files. The DSA counts leave out packages that never had an entry in `trixie-security`. No rebuild was run.

## Noticing

| Way | For | Against |
| --- | --- | --- |
| **Rebuild on a schedule, look at nothing** | Simplest | A new version, a download of 200 to 270 MB and a restart for every router, also when nothing changed. Nobody can say what a version fixed |
| **Compare the image's packages with the archive** | Exact: it asks whether a rebuild would bring a fix. Takes seconds. Apt checks the archive's signature. Says what changed | The manifest has to be published with the image |
| **Debian's security tracker** | Knows CVEs, also those with no fix yet | Its JSON is 104 MB. It mostly tells of what can't be acted on. It doesn't know Raspberry Pi's kernel |

**Recommended: compare.** The check was tried for real: the manifest is written out as a dpkg status file, and apt in a `debian:trixie` container, with `trixie-security` as its only source, lists what is newer. Five images on both architectures took 22 seconds.

- **It must compare the versions itself.** `apt list --upgradable` listed 49 packages for an image with nothing waiting, each "upgradable" to the version it had, because the status file made from a manifest lacks fields apt compares. Taken at its word, it would rebuild every night.
- **On x86-64 the kernel is found through `linux-image-amd64`.** The kernel's own package has its version in its name, so its successor is another package.
- **A release with no manifest counts as behind.**
- **Raspberry Pi's archive has no security suite,** so there any newer kernel or radio firmware counts as a fix.
- **Fixes too small for an advisory** come with Debian's point releases ([security FAQ](https://www.debian.org/security/faq)), not through `trixie-security`. A rebuild takes them along; they don't start one.

## Every source

| Source | Today | With this design |
| --- | --- | --- |
| **Debian, both platforms** | Fresh at each build | Noticed daily, rebuilt by itself |
| **Raspberry Pi's kernel** | Pinned: `linux-image-6.18.65+rpt-rpi-v8` in `image/raspberry-pi/mkosi.conf`, so the lab's virtio modules match (ADR 0013) | No pin: the newest, `linux-image-rpi-v8`, noticed daily |
| **Raspberry Pi's radio firmware** | Fresh at each build, from their archive | Compared with their archive too |
| **The board's EEPROM firmware** | Not in the image | Unchanged: Wrenway doesn't write it |
| **OpenWrt (EA7500)** | Release and image builder pinned by hash; no workflow publishes an image | Nothing until images are published; then the same comparison, with its feeds |
| **Rust crates, the web UI's packages** | Pinned by the lock files; nothing watches them | The pipeline builds the fixed version into each ring; Dependabot fixes `main` |
| **Tailscale plugin** | `tailscale.yml` opens an issue | Unchanged |

**Raspberry Pi has no security suite.** Its archive has one `trixie` suite, and nothing in it marks a fix. So any newer kernel counts as one. They came between two and eight weeks apart since May. Their newest is 6.18.65 (1 Dec), which is what the image has, while kernel.org is at 6.18.71 (23 Dec). A Pi therefore runs some weeks behind, whatever Wrenway does.

**Without the pin,** the image takes `linux-image-rpi-v8`, which always leads to the newest. The pin came in with the Pi's image (#265) and is written down in ADR 0013 as "a deliberate change", because the hands-on lab builds virtio modules for exactly one kernel (`xtask/src/lab/pi.rs`: the version and five file hashes). The lab should follow the image instead: read which kernel it has, and take the hashes from the archive's signed index. ADR 0013 is changed with it. That name also carries the image to a new kernel series, as it did from 6.12 to 6.18 this year. No test covers the Pi's Ethernet and radio, so there the trial on the box is the only check.

**OpenWrt** isn't in any published image yet, so there is nothing to patch. It supports only its newest major release ([announcement, 8 Dec 2026](https://lists.openwrt.org/pipermail/openwrt-announce/2026-December.txt)): 25.12 now, the next expected in February 2027. Our pin, 25.12.7, is the newest. Its package feeds are rebuilt in between: Unbound, FreeRADIUS and hostapd there are from 22 and 23 December, after the release. The image builder reads those feeds, so a rebuild brings package fixes, while the kernel comes only with a new release. `https://downloads.openwrt.org/.versions.json` names the newest release.

**Compiled in.** A check of both lock files (770 packages) against [OSV](https://osv.dev) found no advisory for the web UI's, and three crates with a fixed version out:

| Crate | Ours | Fixed in | Advisory |
| --- | --- | --- | --- |
| `serde_json` | 1.0.154 | 1.0.157 | RUSTSEC-2026-0649, -0650, -0659 |
| `url` | 2.5.8 | 2.5.9 | RUSTSEC-2026-0592 |
| `p521` | 0.14.0 | 0.14.1 | RUSTSEC-2026-0662 |

All three are in the router's programs. Whether the flaws can be reached there wasn't looked into. **All three can be fixed in `Cargo.lock` alone:** tried on a copy, `cargo audit` then finds nothing and the core and the HAL compile. `cargo update -p url` left `url` where it was without a word, since 2.5.9 also needs a newer `form_urlencoded`; naming the version (`--precise 2.5.9`) raised both. So the pipeline must name the fixed version, and check again afterwards. Seven more are only marked unmaintained. This shows the gap: these came out between 20 November and 9 December, and nothing said so. Dependabot alerts and security updates are both off for the repository. It reads Cargo's and pnpm's lock files, and is GitHub's own, so nothing new is trusted.

## Which ring

**All three, the same way:** the newest version in the ring, its own commit, built again. For Stable, building `main` instead would bring its unreleased features. Older versions get nothing.

The workflow runs from `main` ([schedules only run there](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows)) and hands `build.yml` the commit to check out. `WRENWAY_VERSION` already lets the pipeline name the version. A ring whose newest version has no fix waiting isn't built. `nightly.yml` and `canary.yml` stay as they are.

## The version number, and where it is published

**`0.1.9.1`, then `0.1.9.2`;** `0.1.18-nightly.20261224.1`; `0.1.21-canary.1`. What comes before says which Wrenway it is, the last number which rebuild: one more than the highest in the release.

- `compare` in `crates/upgrade-file` already orders it: `0.1.9` < `0.1.9.1` < `0.1.10`. `image_version` accepts it too.
- It orders the other two rings' the same way, and `Ring::of` in the core already takes them. For Stable it takes three numbers only, so it must learn the fourth.
- The alternatives fail: `0.1.9-r1` sorts *before* `0.1.9`; in `0.1.9+1` the end doesn't count; `0.1.10` belongs to the next commit on `main`.

**Add the files to the release that is there; don't make a new one.** GitHub blocks the obvious way. Creating a release on a commit whose `.github/workflows/` differ from `main`'s takes a permission that ["the `GITHUB_TOKEN` available to GitHub Actions cannot be authorized for"](https://docs.github.com/en/rest/releases/releases#create-a-release). An old release's commit nearly always differs: five workflow files have been changed or added since 0.1.0. It would work in a test today and fail weeks later. The way around is a personal token that may rewrite the workflows, kept as a secret beside the release key.

Adding files needs none of that. `plugins.yml` already does it: on 24 December it added files to the `plugins` release, whose commit has other workflows than `main`. It is also simpler:

- the tag stays on the commit that was built, and `version.rs` stays as it is;
- the release keeps its date, which settles the three days (below);
- the core must read a release's versions from its files' names, not its tag alone.

Editing the release's text is blocked the same way, so what a rebuild fixed goes in a file beside the image.

## How much by itself

All of it. What must pass, with no human:

1. **The behaviour suite, on that commit, with today's packages.** It tests the HAL against the same package list the image ships: dnsmasq, Unbound, hostapd, nftables, FreeRADIUS. Its container needs an `apt-get upgrade`, since the base image is pinned by digest and what is already in it stays old. When a crate or a web package changed, the other suites run too.
2. **The image is built, signed and checked** as every official one is.
3. **The image starts,** once that is built. No CI job boots an image today. `cargo xtask upgrade-test --format` installs one and upgrades it in QEMU, on x86-64. GitHub's Linux runners [support hardware acceleration](https://docs.github.com/en/actions/reference/runners/github-hosted-runners), but the test hasn't been run there. The Pi can't be proven this way.

Then each router's own trial: a version that doesn't start, stay healthy and route is fallen back from.

**The three days.** Stable's wait gives time to withdraw a bad *Wrenway*. **The days count from the release, and a rebuild adds none.** That comes for free when the files join the release. So a fix is taken the next night, but for one case: a release less than three days old is still waited out, with its fixes. Waiting for each rebuild would delay a fix 3.8 days on average, going by the last six months.

**What it means for a router.** Going by the last six months, a Stable router on x86-64 would have restarted into a rebuild on 37 nights.

**Going back has to hold.** Today a version the owner went back from is withheld until a newer one exists. With rebuilds, that may be the next day. The rule should be: a router that runs an older release and withholds any build of a release doesn't take that release's rebuilds. A router already on the release still takes them, so one bad rebuild doesn't end its fixes.

## When it fails

- **One issue,** never two, that says which ring is waiting for what and links the run that failed. The run that succeeds closes it. It is written for an agent to work from.
- **GitHub's own mail** about a failed scheduled run goes only to [whoever last changed its schedule](https://docs.github.com/en/actions/concepts/workflows-and-actions/notifications-for-workflow-runs).
- **The 60 days:** GitHub [switches off schedules](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/disable-and-enable-workflows) in a public repository after 60 days with no activity, and doesn't define activity. The workflow can enable itself on each run through GitHub's API. Whether that restarts the 60 days isn't documented, so it is a precaution and not a guarantee.
- **Lateness:** with runs seven hours late, the check belongs around midday UTC, to be done before the routers' night in Europe.

## Dependabot, without a human

The routers don't wait for Dependabot: the pipeline builds a fixed crate or web package into each ring by itself, by raising it in the lock file. The lock file it built with is published beside the image. Dependabot is there so `main` gets the same fix.

1. **Security updates only,** never "a newer version is out", grouped in one pull request per language ([`applies-to: security-updates`](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-options-reference)).
2. **The daily workflow merges it** when every check is green and it changes nothing but dependency files.
3. **Anything else becomes the one issue above:** a red check, or a fix that needs our code changed. An agent, started on a schedule, picks it up and prepares a pull request. The owner says "merge it".
4. **Alerts stay on the Security tab,** and their mail is turned off in the owner's own notification settings. An alert with no fix out needs nothing from anyone.

What it takes:

- `main` has no branch protection and auto-merge is off. The workflow doing the merge needs neither.
- **A merge made with the workflow's own token starts no other workflow** ([GitHub's docs](https://docs.github.com/en/actions/concepts/security/github_token)), so CI and Canary wouldn't run on it, and Nightly would then refuse the commit. Starting them by hand from the workflow (`workflow_dispatch`) is allowed. `ci.yml` needs that trigger, and `ci-passed.yml` must accept such a run.
- `ci.yml`'s release key job must be skipped for Dependabot, whose runs [get no Actions secrets](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-on-actions).
- `AGENTS.md` gets the exception: these pull requests merge without the owner, and without being brought up to date first.

## Left to the owner

1. **The Dependabot plan above:** may its pull requests merge by themselves when everything is green?
2. **Processor microcode** (last section): add it to the x86-64 image? Recommended: yes, not urgent.

## The tickets

1. **Each release says what is in it.** The manifest of each platform's image, published beside it.
2. **A router takes a rebuilt version of its ring.** Versions read from a release's files, the fourth number, the days counted from the release, and going back that holds.
3. **The Pi's kernel is no longer pinned,** and the lab follows the image's.
4. **The daily security pipeline:** the operating system's packages, on all three rings. After 1 to 3.
5. **The pipeline fixes crates and web packages too.** After 4. `serde_json`, `url` and `p521` prove it.
6. **A rebuilt image is started before it is published.** After 4.
7. **Dependabot, without a human.** After 5. Turned on earlier, it would open pull requests for the three crates kept for the proof.

The maintainer tags a release after 1 to 3. With the three crates still old in it, that release is what proves 4 and 5 on Stable.

It needs no new secret. The only new tool is RustSec's `cargo-audit`; pnpm has its own check. No tool had to be left out for where its maintainers are.

## Processor microcode

A processor has small programs of its own inside it, its microcode, and its maker corrects flaws in the chip by replacing them. It is lost at power-off, so either the computer's firmware or the operating system loads it again at every start. Our x86-64 image doesn't, so a router has only what its firmware brings, and a small PC's maker often stops updating that.

**How serious: low for a router.** Most of these flaws let a program already running on the computer read what another program has in memory. A router runs only its own programs and its plugins, so an attacker must have got in already. Some of the corrections are for crashes.

**What it takes:** two Debian packages, `intel-microcode` (a 12 MB download) and `amd64-microcode` (under 1 MB), from the same non-free section the image takes the USB network card's firmware from. After that the pipeline keeps them patched: Debian sends Intel's through `trixie-security`.

## Also found

- **Debian's security team doesn't officially cover** `non-free-firmware`, where that firmware comes from.
- **Trixie** gets the security team's support for three years from its release, so to about August 2028, and [long-term support](https://wiki.debian.org/LTS) until 30 June 2030.
