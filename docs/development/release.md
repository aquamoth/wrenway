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

Canary, nightly and rc builds are GitHub prereleases, never its *Latest*. Each release holds, for both platforms, the image compressed with Zstandard (`wrenway-0.1.9-x86-64.img.zst`, `wrenway-0.1.9-rpi5.img.zst`), which installs a box and upgrades one, and `SHA256SUMS`. Official builds are of the shipped profile only.

## How a build is published

1. **Canary**, on every push to `main`: `build.yml` builds both platforms' official images (`cargo xtask image [--pi] --official`), and once CI has passed on the commit (`ci-passed.yml`), `publish.yml` publishes them and deletes the older canary builds with their tags. A newer merge cancels an older run.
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

Every image is built with its version in it (the partition labels, `IMAGE_VERSION`, the upgrade file's manifest), so each ring builds its own: nothing is rebuilt with another version stamped in. A published build doesn't run the tests: it is published only once the CI run of its commit on `main` has passed.

**On a pull request**, `canary.yml` builds the branch's dev images, signed with the development key, and publishes nothing; `ci.yml` runs the quick and heavy suites and `cargo xtask release check` (below).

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

`cargo xtask release check` opens it and checks `release/signers.md` names it, signing nothing; CI runs it on every pull request and push to `main`. Only `canary.yml` on `main`, `nightly.yml` and `release.yml` sign with it.

## Later

Revoking or retiring a release key, withdrawing a release and handing the root over are each built by the release that first needs them; a box understands only `root` and `signer` rows until then, and reads past the rest.
