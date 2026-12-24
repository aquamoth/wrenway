# A security fix in the operating system reaches every router by itself

Research for [#415](https://github.com/aquamoth/wrenway/issues/415), done 2026-12-24 on `main` at `8d5f7119`. Nothing was changed, published or tagged.

## The answer

A scheduled workflow compares the packages of the published image with Debian's security archive every day. When a fix is waiting, it builds **the last release's own commit** again, so only the packages are new, and adds the image **to that same GitHub release** as `0.1.9.1`. Routers on Stable take it at night, as they take any version. It is signed, tried and fallen back from as any other.

Three things in the repository stand in the way today:

1. **No published image says what is in it.** mkosi writes a manifest, and it is thrown away with the runner.
2. **The Raspberry Pi's kernel is pinned to one exact version,** so a rebuild never brings a kernel fix there.
3. **The only stable release, 0.1.0, can't take part.** It was made before routers updated themselves ([#399](https://github.com/aquamoth/wrenway/issues/399)) and in the old file format. This starts with the first release tagged after it is built.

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
- **Fixes too small for an advisory** come with Debian's point releases ([security FAQ](https://www.debian.org/security/faq)), not through `trixie-security`. A rebuild takes them along; they don't start one.

## Every source

| Source | Today | With this design |
| --- | --- | --- |
| **Debian, both platforms** | Fresh at each build | Noticed daily, rebuilt by itself |
| **Raspberry Pi's kernel** | Pinned: `linux-image-6.18.65+rpt-rpi-v8` in `image/raspberry-pi/mkosi.conf`, so the lab's virtio modules match (ADR 0013) | Official images take the newest of the pinned series, 6.18; a new series is an issue for the maintainer |
| **Raspberry Pi's radio firmware** | Fresh at each build, from their archive | Compared with their archive too |
| **The board's EEPROM firmware** | Not in the image | Unchanged: Wrenway doesn't write it |
| **OpenWrt (EA7500)** | Release and image builder pinned by hash; no workflow publishes an image | An issue when OpenWrt has a newer release |
| **Rust crates, the web UI's packages** | Pinned by the lock files; nothing watches them | Dependabot opens the pull request; the fix is a commit |
| **Tailscale plugin** | `tailscale.yml` opens an issue | Unchanged |

**Raspberry Pi has no security suite.** Its archive has one `trixie` suite, and nothing in it marks a fix. So any newer kernel of the series counts as one. They came between two and eight weeks apart since May. Their newest is 6.18.65 (1 Dec), which is what the image has, while kernel.org is at 6.18.71 (23 Dec). A Pi therefore runs some weeks behind, whatever Wrenway does. Their archive moved from the 6.12 series to 6.18 under one package name, `linux-image-rpi-v8`, which is why the series should be named and not just the newest taken.

**OpenWrt** supports only its newest major release ([announcement, 8 Dec 2026](https://lists.openwrt.org/pipermail/openwrt-announce/2026-December.txt)): 25.12 now, the next expected in February 2027. Our pin, 25.12.7, is the newest. Its package feeds are rebuilt in between: Unbound, FreeRADIUS and hostapd there are from 22 and 23 December, after the release. The image builder reads those feeds, so a rebuild brings package fixes, while the kernel comes only with a new release. Once EA7500 images are published, the same comparison can be made with that feed. `https://downloads.openwrt.org/.versions.json` names the newest release.

**Compiled in.** A check of both lock files (770 packages) against [OSV](https://osv.dev) found no advisory for the web UI's, and three crates with a fixed version out:

| Crate | Ours | Fixed in | Advisory |
| --- | --- | --- | --- |
| `serde_json` | 1.0.154 | 1.0.157 | RUSTSEC-2026-0649, -0650, -0659 |
| `url` | 2.5.8 | 2.5.9 | RUSTSEC-2026-0592 |
| `p521` | 0.14.0 | 0.14.1 | RUSTSEC-2026-0662 |

All three are in the router's programs. Whether the flaws can be reached there wasn't looked into. Seven more are only marked unmaintained. This shows the gap: these came out between 20 November and 9 December, and nothing said so. Dependabot alerts and security updates are both off for the repository. It reads Cargo's and pnpm's lock files, and is GitHub's own, so nothing new is trusted.

## Which ring

**Stable: the last release's commit, built again.** Building `main` instead would bring its unreleased features. The scheduled workflow runs from `main` ([schedules only run there](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows)) and hands `build.yml` the commit to check out. `WRENWAY_VERSION` already lets the pipeline name the version. Only the newest release is rebuilt.

**Nightly: one more reason to build.** `nightly.yml` skips a night when `main` hasn't moved. It should also build when a fix is waiting. The date already gives it a version.

**Canary: nothing.** It gets the fixes with the next merge.

**A fix in a crate** is a commit on `main` and reaches Stable with the next release the maintainer tags. A branch for old releases isn't worth it until `main` holds something that can't be released.

## The version number, and where it is published

**`0.1.9.1`, then `0.1.9.2`.** The first three numbers say which Wrenway it is, the fourth which rebuild. The next number is one more than the highest in the release.

- `compare` in `crates/upgrade-file` already orders it: `0.1.9` < `0.1.9.1` < `0.1.10`. `image_version` accepts it too.
- `Ring::of` in the core takes three numbers only, so it must learn the fourth.
- The alternatives fail: `0.1.9-r1` sorts *before* `0.1.9`; in `0.1.9+1` the end doesn't count; `0.1.10` belongs to the next commit on `main`.

**Add the files to the release that is there; don't make a new one.** GitHub blocks the obvious way. Creating a release on a commit whose `.github/workflows/` differ from `main`'s takes a permission that ["the `GITHUB_TOKEN` available to GitHub Actions cannot be authorized for"](https://docs.github.com/en/rest/releases/releases#create-a-release). An old release's commit nearly always differs: five workflow files have been changed or added since 0.1.0. It would work in a test today and fail weeks later. The way around is a personal token that may rewrite the workflows, kept as a secret beside the release key.

Adding files needs none of that. `plugins.yml` already does it: on 24 December it added files to the `plugins` release, whose commit has other workflows than `main`. It is also simpler:

- the tag stays on the commit that was built, and `version.rs` stays as it is;
- the release keeps its date, which settles the three days (below);
- the core must read a stable release's versions from its files' names, not its tag alone.

Editing the release's text is blocked the same way, so what a rebuild fixed goes in a file beside the image.

## How much by itself

**What must pass, with no human:**

1. The commit is a published release, so CI passed on it once.
2. **The behaviour suite, on that commit, with today's packages.** It tests the HAL against the same package list the image ships: dnsmasq, Unbound, hostapd, nftables, FreeRADIUS. Its container needs an `apt-get upgrade`, since the base image is pinned by digest and what is already in it stays old.
3. **The image starts.** No CI job boots an image today. `cargo xtask upgrade-test --format` installs one and upgrades it in QEMU, on x86-64. GitHub's Linux runners [support hardware acceleration](https://docs.github.com/en/actions/reference/runners/github-hosted-runners), but the test hasn't been run there. The Pi can't be proven this way.
4. The image is built, signed and checked as every official one is.

Then each router's own trial: a version that doesn't start, stay healthy and route is fallen back from. It can't catch what still routes, such as worse Wi-Fi.

**The three days.** Stable's wait gives time to withdraw a bad *Wrenway*. In a rebuild, Wrenway is the same as in the release that has already waited. **So the days count from the release, not the rebuild.** That comes for free when the files join the release. Routers then take a rebuild the next night, and one made the day after a release doesn't cut that release's own three days short. If each rebuild waited for itself, a fix would take 3.8 days on average and 8 at worst, going by the last six months, because a newer rebuild starts the wait over.

There is no lane for serious fixes: Debian's list of advisories names no severity to choose by, and with this rule none is needed.

**How often.** Each rebuild restarts every router at night and overwrites the version it could go back to. Going by the last six months:

| Stable rebuilt | Rebuilds in six months | A fix waits, on average | At worst |
| --- | --- | --- | --- |
| Whenever a fix is waiting | 37 | 0 days | 0 days |
| **At most once a week** | 24 | 2.7 days | 6 days |

Most weeks bring something, so weekly saves about a third of the restarts. Either way the maintainer can start one by hand at once.

**Going back has to hold.** Today a version the owner went back from is withheld until a newer one exists. With rebuilds, that is a few days later. The rule should be: a router that runs an older release and withholds any build of a release doesn't take that release's rebuilds. A router already on the release still takes them, so one bad rebuild doesn't end its fixes.

## When it fails

- **An issue,** as `tailscale.yml` does: "0.1.9 is waiting for security fixes", with the packages and the run that failed. One at a time, closed by the run that succeeds. It covers a failed check too.
- **GitHub's own mail** about a failed scheduled run goes only to [whoever last changed its schedule](https://docs.github.com/en/actions/concepts/workflows-and-actions/notifications-for-workflow-runs).
- **The 60 days:** GitHub [switches off schedules](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/disable-and-enable-workflows) in a public repository after 60 days with no activity, and doesn't define activity. The workflow can enable itself on each run through GitHub's API. Whether that restarts the 60 days isn't documented, so it is a precaution and not a guarantee. The repository is far from that quiet.
- **Lateness:** with runs seven hours late, the check belongs around midday UTC, to be done before the routers' night in Europe.

## Recommended design

1. Every published release carries each image's manifest.
2. A daily workflow compares the newest stable release with `trixie-security` and Raspberry Pi's archive.
3. When something is waiting and the last rebuild is a week old, it builds the release's commit as `0.1.9.N`, runs the behaviour suite and the boot test, and adds the files to the release.
4. Nightly builds on a waiting fix as well.
5. Routers take a rebuild the next night, once its release is three days old.
6. A failure opens an issue.
7. Dependabot watches what is compiled in. A daily check opens an issue for a new OpenWrt release or a new Raspberry Pi kernel series.

It needs no new secret and no third-party action, so nobody new to trust. No tool had to be left out for where its maintainers are.

## The owner's choices

1. **How often may Stable be rebuilt?** Recommended: at most once a week, and by hand at any time. Otherwise: whenever a fix is waiting.
2. **Does a rebuild wait three days of its own?** Recommended: no, the days count from its release.
3. **May the Pi's kernel follow its series without anyone trying it on a board?** Recommended: yes, within 6.18; the trial falls back from one that doesn't route. Otherwise: an issue each time, and a pull request.
4. **Turn on Dependabot's alerts and security updates?** Recommended: yes. It is a setting of the repository. Its fixes reach Stable with the next release tagged.

## The tickets it would be cut into

1. **Each release says what is in it.** Publish the manifest of each platform's image beside it.
2. **A router takes a rebuilt release.** The fourth number in `Ring::of`, versions read from a stable release's files, the days counted from the release, and going back that holds. *Must be in the release that is to be rebuilt.*
3. **The Pi's official image takes its series' newest kernel.** The lab keeps its pinned one. *Must be in that release too.*
4. **A waiting fix rebuilds the last release.** The check, `build.yml` with a commit to build, the behaviour suite with today's packages, adding the files, and the issue when it fails. After 1 to 3.
5. **A rebuilt image is started before it is published.** `upgrade-test` on GitHub's runners. After 4, or before if it proves easy.
6. **Nightly builds for a waiting fix too.** After 1.
7. **Dependabot, and an issue for a new OpenWrt release or Pi kernel series.** `ci.yml`'s release key job must be skipped for Dependabot, whose runs [get no Actions secrets](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-on-actions). Stands alone.

After 1 to 4, the maintainer tags a release. That is the first one that fixes itself.

## Found on the way

- **The three crates above** can be updated now, in a small pull request.
- **The x86-64 image has no processor microcode.** Neither `intel-microcode` nor `amd64-microcode` is in it, so those fixes come only with the computer maker's firmware. `trixie-security` carries Intel's. Worth a ticket of its own.
- **Debian's security team doesn't officially cover** `non-free-firmware`, where `firmware-realtek` comes from.
- **Trixie** gets the security team's support for three years from its release, so to about August 2028, and [long-term support](https://wiki.debian.org/LTS) until 30 June 2030.
