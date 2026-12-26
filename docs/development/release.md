# Releases and keys

How an official build is made, published and trusted. Settled on [Map: lasting trust in Wrenway firmware releases](https://github.com/aquamoth/wrenway/issues/324); the signers file's format is in [`design/upgrades.md`](../design/upgrades.md), "Keys". The pipeline follows an earlier private project's.

## Rings

Every official build comes from a commit on `main`, built by CI, and is published on GitHub in one of four rings:

| Ring | When | Version and tag | Kept |
| --- | --- | --- | --- |
| canary | every merge to `main` (`canary.yml`) | `0.1.7-canary`, tag `v0.1.7-canary` | the newest |
| nightly | 03:17 UTC, when `main` has moved since the last (`nightly.yml`) | `0.1.8-nightly.20270110`, tag `v0.1.8-nightly.20270110` | the last 7 |
| rc | the maintainer pushes `v0.1-rcN` (`release.yml`) | `0.1.9-rc`, tag `v0.1.9-rc` | all |
| stable | the maintainer pushes `v0.1` (`release.yml`) | `0.1.9`, tag `v0.1.9` | all |

Canary, nightly and rc builds are GitHub prereleases, never its *Latest*. Each release holds, for both platforms, the image compressed with Zstandard (`wrenway-0.1.9-x86-64.img.zst`, `wrenway-0.1.9-rpi5.img.zst`), which installs a box and upgrades one, the packages in that image with their versions (`wrenway-0.1.9-x86-64.manifest`, mkosi's list as JSON), and `SHA256SUMS`. Official builds are of the shipped profile only.

**Routers follow a ring** (stable unless the owner changes it) and take its newest version by themselves at night ([`design/upgrades.md`](../design/upgrades.md#releases-and-automatic-updates)), reading GitHub's list of releases: the tag, when it was published, and its images' names with their digests. A stable release is taken three days after it was published, so a bad one can be withdrawn meanwhile: delete the GitHub release. A nightly or canary build is taken the next night. No ring offers a release candidate.

## How a build is published

1. **Canary**, on every push to `main`: `build.yml` builds both platforms' official images (`cargo xtask image [--pi] --official`) and starts the x86-64 one (below), and once CI has passed on the commit (`ci-passed.yml`), `publish.yml` publishes them and deletes the older canary builds with their tags. A newer merge cancels an older run.
2. **Nightly**, at 03:17 UTC: if `main` has moved since the newest nightly build, its commit is built and published the same way.
3. **Release candidate or release**: tag a commit on `main` with the minor and push the tag.

   ```sh
   git switch main && git pull
   git tag -a v0.1-rc1 -m "Wrenway 0.1 rc1"     # or v0.1 for the release
   git push origin v0.1-rc1
   ```

   `release.yml` counts the commit's version (`0.1.9-rc`, or `0.1.9`), builds it, and once CI has passed on the commit, publishes it on the tag `v0.1.9-rc` (or `v0.1.9`) made on the same commit. The tag must name the minor the commit is in, and a commit has one build of each ring, so a second rc tag on the same commit fails: tag a later commit.

   A later release of the same minor (`0.1.1` after `0.1.0`) moves the minor's tag to the later commit and pushes it again. The patch still counts from the first release's tag (`v0.1.0`), which stays where it is.

   ```sh
   git switch main && git pull
   git tag -f -a v0.1 -m "Wrenway 0.1.1"
   git push -f origin v0.1
   ```

Every image is built with its version in it (the partition labels, `IMAGE_VERSION`, the upgrade file's manifest), so each ring builds its own: nothing is given another version after it is built. A published build doesn't run the tests: it is published only once the CI run of its commit on `main` has passed.

**The x86-64 image is started before it is published**, the file itself: `cargo xtask boot-test <image.img.zst>` runs it live from its stick in QEMU/KVM (under a minute on a desktop computer; it needs QEMU x86-64 and OVMF), and passes once a device on its LAN port is offered an address by DHCP, which takes the kernel, `/usr`'s verity, the core, the HAL and the DHCP server. The box's console is in `target/boot-test/console.log`. The Raspberry Pi's isn't: without KVM it takes too long there.

**On a pull request**, `ci.yml` runs the quick and heavy suites, packs the plugins with the development key, and runs `cargo xtask release check` (below); `canary.yml` runs after merging to `main` (and can be started by hand on a branch via `gh workflow run canary.yml --ref <branch>` to build dev images signed with the development key and start the x86-64 one without publishing).

## Rebuilds with security fixes

A security fix in what Wrenway is built from reaches every router that updates by itself without anybody doing a thing: `security.yml` runs once a day, around midday UTC, and builds the newest release of each ring again when it misses one. At most three builds come of one fix, since only a ring's newest version is supported. There is no waiting and no saving up.

A **rebuild** is the release's own commit built again: the same Wrenway, on the packages of today. It is published as more files in the same release, under the release's version with a number more: `0.1.9.1`, `0.1.18-nightly.20261224.1`, `0.1.21-canary.1`, and the next one counts on. It is newer than its release and its earlier rebuilds, and older than the next release. It has no tag, so versions counted from tags pass it over, and it goes when its release does. Routers take it the next night, a Stable one too ([`design/upgrades.md`](../design/upgrades.md#releases-and-automatic-updates)). Beside its images are their manifests, `wrenway-<version>-fixes.md`, which says what is fixed, and, when crates or web packages were raised, `wrenway-<version>.patch`, the changes to the release's commit.

What a run does:

1. **Dependabot's pull requests** that are green are merged into `main` (below).
2. **It looks** (`cargo xtask security look <folder>`, `xtask/src/security.rs`, which runs anywhere with podman, `gh`, `cargo-audit` and pnpm) at the newest build of each ring's newest release:
   - **Packages:** apt compares the manifests with Debian's security archive, and the Raspberry Pi's kernel and radio firmware with Raspberry Pi's, whose every new version counts: that archive doesn't say which are for security. A build that lists no packages misses them all.
   - **Crates and web packages** that ship: `cargo audit` ([RustSec](https://rustsec.org)) and `pnpm audit` read the release's lock files. Each with an advisory is raised to the nearest version with the fix, in a copy of the commit. An advisory nobody has fixed is passed over.

   The canary build is left alone while a newer one is being made. A release from before the `.img.zst` files (`v0.1.0`) is passed over: Stable takes part from the next release.
3. **It tests** each rebuild: every suite but lint when crates or web packages were raised, else the behaviour suite, whose container installs the newest packages (`rebuild.yml`). If the suites fail with the raised crates, the packages' fixes are tested and published without them: they never wait for each other.
4. **It builds** both official images, starts the x86-64 one, as for every published build, checks that nothing is missing any more (`cargo xtask security settled <folder>`), and publishes.
5. **It reports** what it couldn't do in one issue, labelled `security-fixes` and `ready-for-agent`: a crate whose fix needs a change to the code, a test or a build that failed, a pull request that is red. It rewrites the issue each day, and closes it when a run gets everything out. No issue: nothing to do.

To start a run by hand, after merging what an issue asked for, say: `gh workflow run security.yml`. Each run also keeps its own schedule on, which GitHub stops in a repository where nothing happened for 60 days.

**Dependabot** keeps `main` itself fixed, so the next nightly build and release start without the holes. It opens a pull request for security updates alone (`.github/dependabot.yml`), one for all crates and one for all web packages. The daily run merges one by itself when it is Dependabot's own, by its own signed commits, changes nothing but `Cargo.toml` and lock files and the web UI's `package.json`, and passed CI. It needn't be up to date with `main`: CI runs on `main` after the merge, and the canary build waits for it. The run starts both, since a merge a workflow makes starts none.

## Plugins

Plugins have versions of their own and are published apart from Wrenway, by hand: measure its memory ([`plugins.md`](plugins.md#what-it-needs)), raise the version in the plugin's `Cargo.toml`, merge to `main`, and

```sh
gh workflow run plugins.yml                              # every plugin with a new version
gh workflow run plugins.yml -f plugins="words bells"     # those alone
```

`plugins.yml`, on `main` only, builds them for both platforms (`cargo xtask plugin --official`), signs them with the release key and adds them to the published index, with the next serial number. Once CI has passed on the commit it uploads the files, then the index, to one permanent prerelease, tagged `plugins`. Routers read the index there. The tag is no version, so the versions counted from tags and the pruning of canary and nightly builds pass it over; never delete it. The example is never published ([`plugins.md`](plugins.md)).

- **The first run comes before the first build with the plugin host goes out,** also while there is no plugin to publish: its index lists none. Without an index, a router says "The list couldn't be fetched".
- **A published version never changes.** The run stops if a file it built has other bytes than the one published by that version: raise the version, or name only the plugins you mean. The same bytes are passed over, and a run with nothing new fails and says so.
- **One run at a time.** The next one waits, and a third cancels the one waiting, so publish several plugins in one run.
- **Older versions stay listed** as long as their files are in the release.
- **To withdraw a version**, delete its files, both platforms', and start a run right away, since the index lists them until then:

  ```sh
  gh release delete-asset plugins words-1.1.0-x86-64.wrenway-plugin
  gh release delete-asset plugins words-1.1.0-arm64.wrenway-plugin
  gh workflow run plugins.yml -f plugins=words
  ```

  The run takes the version off the index, also when it is still the one on `main`, and with nothing else to publish. It is withdrawn for good: the index remembers its files, and every later run passes them over. Publish the plugin again under a higher version. A router that has the withdrawn version runs it until then, and says that it was withdrawn.
- **A run that breaks off** is followed by a new one: `gh workflow run plugins.yml`, not GitHub's "Re-run jobs", which publishes what the old run built. That one stops if another index was published in the meantime. The files go up before the index that lists them, and the index's copy, `index-copy.tar`, before `index.tar` is replaced, which GitHub does by deleting it first. The next run reads the copy if `index.tar` is gone.
- **Files and no index at all** stop a run, since an index that starts again from serial 1 is refused by every router that has seen a newer one. If no index was ever published, delete the release (`gh release delete plugins --cleanup-tag`) and run it again. Otherwise upload the last index, the artifact `plugins` of the last run that worked, as `index.tar`; GitHub keeps it for 90 days.

## Versions

`cargo xtask version [--ring canary|nightly|rc|stable] [--date YYYYMMDD]` prints the version a build of `HEAD` is made as (`xtask/src/version.rs`); `cargo xtask image` builds it, unless `WRENWAY_VERSION` names one, as the pipeline does.

- The version comes from the tags. The maintainer chooses major and minor by pushing `vX.Y-rcN` or `vX.Y`; the patch is the number of commits on the first-parent line since the oldest tag of the highest minor in the commit's history, so every commit on `main` has its own patch and a new minor starts at 0. Patch numbers jump with the merges (`0.1.0`, then `0.1.7`). The pipeline's own tags (`v0.1.7-canary`, `v0.1.8-nightly.…`, `v0.1.9-rc`) never count; a release's `v0.1.9` counts the same as `v0.1`.
- A ring's word orders the builds of one commit: `canary` < `nightly.…` < `rc` < the release.
- Any other build is a dev build, `0.1.8-dev`; without a tag in sight, `0.0.0-dev`, which a ring refuses to publish.
- The commit (`+a1b2c3d`) is semantic versioning's build metadata: `cargo xtask version` prints it, and the image leaves it out, since a partition's label holds 36 characters.

## Development builds

Nothing to do. `cargo xtask image` signs every upgrade file with the development key, `release/development-key.pem`, committed and public on purpose, and every image it builds takes files signed with it. Official images never carry it: `xtask/src/upgrade_file.rs` refuses to lay it into one (`check_official`), and its tests prove it.

## The release keys, made once

The maintainer made them once, on their own computer, with `cargo xtask release keys <folder>`, which asks for a password for each key, twice (or reads `WRENWAY_ROOT_PASSWORD` and `WRENWAY_RELEASE_PASSWORD`), and writes:

- `root.pem`: the offline root, which signs the signers file and nothing else;
- `release-1.pem`: the first release key, which official upgrade files are signed with;
- `release/signers.md` in the repository: both, signed by the root.

Each key is Ed25519, as PKCS#8 encrypted with its password (PBES2: scrypt with OpenSSL's cost, AES-256-CBC), so `openssl pkey -in root.pem -noout` opens it. The folder stays outside the repository, backed up with an offline copy, the passwords apart from it. A lost root can't be replaced: every box trusts it.

**CI holds the release key** as two repository secrets, set once by the maintainer:

```sh
gh secret set WRENWAY_RELEASE_KEY < ~/wrenway-keys/release-1.pem
gh secret set WRENWAY_RELEASE_PASSWORD
```

`cargo xtask release check` opens it and checks `release/signers.md` names it, signing nothing; CI runs it on every pull request and push to `main`. Only `canary.yml` on `main`, `nightly.yml`, `release.yml`, `security.yml` and `plugins.yml` sign with it.

## Later

Revoking or retiring a release key, withdrawing a release and handing the root over are each built by the release that first needs them; a box understands only `root` and `signer` rows until then, and reads past the rest.
