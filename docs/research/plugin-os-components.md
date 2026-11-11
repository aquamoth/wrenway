# Plugin OS components on a read-only appliance image

Research date: 2026-11-11. Ticket: #29.

**Question.** How can a plugin bring OS-level components, such as the Tailscale daemon from its Debian package, to the first platform's image? That image is Debian 13, built with mkosi, with read-only dm-verity A/B system partitions ([ADR 0001][adr-0001]). Components live on a read/write partition, must survive image updates, and a component that fails to load must be marked broken for the next boot.

**How to read this.** Every claim links to a primary source: man pages and source code at a named tag or commit, or first-party docs. **[tested]** means I ran it myself on 2026-11-11, unprivileged, in a user and mount namespace on a scratch copy of Debian 13's own `systemd` 257.13 packages, or with Tailscale 1.104.6 from its Debian package in a network namespace. **[from source]** means I read it in upstream code or docs but did not run it. **[unverified]** means I found no primary source. Analysis and recommendations are labelled as such. Terms follow `CONTEXT.md` and the progress on #16: core, HAL, HAL plugin, plugin, fallback, access group.

Debian 13 ships systemd **257.13** ([package][deb-systemd]), so the systemd links point at the `v257.13` tag. Upstream is at v262; features that Debian 13 lacks are marked as such. trixie-backports has no newer systemd **[tested]**.

## TL;DR

- **Ship each plugin's OS components as a signed system extension (sysext) image.** A sysext is a disk image whose `/usr` is overlaid on the read-only `/usr` at boot. This is what Flatcar (Tailscale included), TrueNAS (its NVIDIA driver) and systemd's own tooling do. Debian 13 has everything needed: `systemd-sysext` in `systemd`, `systemd-repart` and `mkosi` to build, and `systemd-sysupdate` to fetch. I built a signed, verity-protected Tailscale sysext from the `.deb` without root **[tested]**.
- **Version matching: set our own `SYSEXT_LEVEL` in the image's `os-release`.** An extension then matches on `ID` plus `SYSEXT_LEVEL`, not on `VERSION_ID`, so it survives ordinary image updates. Bump the level only when the ABI changes, for example on a new Debian release. Debian's 257.13 also accepts `ID_LIKE` **[tested]**, which the v257 tag did not **[from source]**.
- **Three sysext behaviours shape the design** **[tested]**:
  - an extension that doesn't match is silently skipped, and the service still succeeds;
  - one unreadable or forbidden extension aborts the whole merge, so every plugin disappears at once;
  - a `.v/` directory picks the newest version before checking compatibility, so it never falls back to an older compatible one.
- **So don't drop images straight into `/var/lib/extensions`.** Keep a component store on `/var`. A small early unit links the chosen, verified, not-broken version of each component into `/run/extensions/` on every boot (TrueNAS does this for NVIDIA). `/run` starts empty each boot, so nothing stale survives.
- **Signing.** Require signed verity with an image policy, and ship the project certificate in `/usr/lib/verity.d/` inside the signed base image. systemd checks the signature in userspace when the kernel keyring can't. An installer can check a downloaded image fully without root before linking it: the policy, the signature over the root hash, and the data against the hash tree **[tested]**.
- **Marking a component broken.** Boot counting judges the whole image and can't single out a plugin. Start plugin services after `boot-complete.target`, as systemd's boot assessment suggests for optional components, so a plugin can never trigger a fallback. Then give each new component version its own trial:
  - mark it "trying" before its first start;
  - mark it "good" once its health check passes;
  - if a boot finds it still "trying", mark it broken and leave it unlinked.
- **Tailscale and the firewall: run it with `--netfilter-mode=off`, and let its HAL plugin give the rules to the HAL.**
  - In mode `on`, Tailscale creates iptables-style `ip`/`ip6` `filter`, `nat` and `mangle` tables. Its `accept` did not stop the appliance table's `drop` (P4) **[tested]**.
  - In mode `nodivert`, its chains sit in `ip filter`, and an `inet` table cannot jump into them **[tested]**.
  - In mode `off`, it leaves netfilter alone but still adds policy routing (prefs 5210–5270, table 52, fwmark bits `0xff0000`) **[tested]**.
- **Units and configuration.** The package's unit requires `/etc/default/tailscaled`, which a sysext cannot ship. A drop-in in the extension replaces it with an optional file that the HAL plugin generates in `/run` **[tested]**. confext isn't needed. Portable services would need the `trusted` profile for Tailscale, which removes the isolation they exist for.
- **Image updates.** Like Flatcar's updater, the core fetches each enabled component for the new image's level before switching, and keeps the old level's version until the new image is kept, so fallback still finds it.
- **WireGuard needs no OS component.** It is in the kernel and in systemd-networkd, which the HAL already drives.

## What the image looks like (ADR 0001, recap)

- Two read-only, dm-verity system slots, updated by systemd-sysupdate, with boot counting by systemd-boot.
- Configs are generated at boot from the core's store; the image holds no state ([ADR 0001][adr-0001]).
- A read/write data partition is implied by "the core's store". `/var` lives there for the rest of this note.
- The ADR says "OS packages can't be added at run time, so plugins must ship some other way". This note proposes that way.

## systemd-sysext

### What it does

- A sysext overlays its `/usr` and `/opt` onto the host's with overlayfs. Files outside them, such as `/etc` and `/var`, are not merged ([man][sx-man-desc]).
- Extensions are found in `/etc/extensions/`, `/run/extensions/` and `/var/lib/extensions/`, as directories or `.raw` images. `/var/lib/extensions/` is the primary place, and the first two are "useful for carrying symlinks" ([man][sx-man-dirs]).
- `systemd-sysext.service` runs `systemd-sysext refresh` after `local-fs.target` and before `sysinit.target` ([unit][sx-unit]). The man page guarantees it has finished "before basic.target is reached" ([man][sx-man-basic]).
- "There is no concept of enabling/disabling installed system extension images: all installed extension images are automatically activated at boot." An empty directory in `/etc/extensions/` masks one ([man][sx-man-enable]). Masking worked **[tested]**.
- Extensions "are supposed to be purely additive", but overlayfs lets them replace files ([man][sx-man-additive]). An extension did shadow a base-image file **[tested]**, so the installer must check for that itself.
- `refresh` leaves "a brief moment where neither the old nor the new overlayfs file system is mounted" ([man][sx-man-refresh]). Installing a plugin at run time briefly hides all extensions' files.

### Version matching

- An extension must carry `/usr/lib/extension-release.d/extension-release.NAME`, where `NAME` is the image name ([man][sx-man-match], [os-release][osr-match]). Its `ID=` must match the host's, or be `_any`. Then `SYSEXT_LEVEL=` must match if defined, and `VERSION_ID=` otherwise. `ARCHITECTURE=` must match if set ([man][sx-man-match]).
- In code ([extension-util.c][eu-validate]):
  - architecture is checked first;
  - `_any` matches any OS;
  - `ID` is compared with the host's `ID` or `ID_LIKE`;
  - the level is compared only when *both* host and extension set it. Otherwise `VERSION_ID` is compared.
- The `ID_LIKE` match is in v257.13 but not in the v257 tag ([v257][eu-validate-v257]). Debian's 257.13 matched an `ID=debian` extension on a host with `ID=wrenway`, `ID_LIKE=debian` **[tested]**.
- A sysext must not contain `/usr/lib/os-release` ([extension-util.c][eu-forbidden]).

I tested the matrix with Debian's 257.13 on a fake host whose `os-release` sets `ID=wrenway`, `VERSION_ID=2026.11.1`, `SYSEXT_LEVEL=1` **[tested]**:

| Extension's release file | Result |
|---|---|
| `ID=wrenway SYSEXT_LEVEL=1` | merged |
| `ID=wrenway SYSEXT_LEVEL=1 VERSION_ID=2026.10.1` (older image) | merged: the level wins |
| `ID=wrenway SYSEXT_LEVEL=2` | skipped: "is for API level '2', but running on API level '1'" |
| `ID=wrenway VERSION_ID=2026.10.1` (no level) | skipped: falls back to `VERSION_ID`, which differs |
| `ID=debian SYSEXT_LEVEL=1` | merged, through `ID_LIKE=debian` |
| `ID=_any` | merged |
| no release file, or a release file under another name | skipped |

**What happens on an A/B update.**
- Extensions on `/var` are shared by both slots.
- If the new image keeps the same `ID` and `SYSEXT_LEVEL`, they keep loading.
- If the level changes, mismatched extensions are skipped silently. The merge logs "No suitable extensions found (N ignored…)" and exits 0 ([sysext.c][sx-ignored], [sysext.c][sx-nosuitable]) **[tested]**.
- So a skipped plugin is invisible to the service manager. The core has to notice it.
- Matching on `VERSION_ID` (Flatcar's choice for dynamically linked extensions) would skip every extension after every image update ([Flatcar docs][fc-docs]).

### Failure modes that shape the design

- **One bad image breaks all of them.**
  - Before merging, sysext reads every discovered image's metadata, and returns on the first error ([sysext.c][sx-meta-abort]). This is still so at v262 ([v262 sysext.c][sx262-meta-abort]).
  - An extension that shipped `/usr/lib/os-release`, placed next to a good one, made `merge` exit 1 with *nothing* merged **[tested]**.
  - A disk image that fails to dissect, fails verity or fails to mount also returns an error out of the merge ([sysext.c][sx-merge-errors]) **[from source]**. I could not test this unprivileged: it needs loop devices.
- **`.v/` directories don't fall back by compatibility.**
  - Since v256, `NAME.v/` holds versioned files `NAME_VERSION[_ARCH][+LEFT[-DONE]].raw`. The newest is picked, preferring entries with tries left ([systemd.v][sv-man], [vpick.c][vpick-order]). sysext uses this with `PICK_TRIES` ([discover-image.c][di-vpick]).
  - With 1.104.5 and 1.104.6+0-3, it picked 1.104.5. With only 1.104.6+0-3, it still picked that one: a zero counter only lowers priority. Nothing renamed the counter **[tested]**.
  - With a level-1 and a newer level-2 version on a level-1 host, it picked the level-2 one, found it incompatible, and merged nothing **[tested]**.
  - So `.v/` can't hold versions for both slots' levels, and can't exclude a broken version.
- **Symlinks work.** `/run/extensions/tailscale` → a store directory elsewhere merged **[tested]**. Symlinks to `.raw` files are followed too ([discover-image.c][di-symlink]). TrueNAS relies on this.

### Signing and verity

- Images can be naked filesystems or GPT disk images (DDIs) with verity and a verity-signature partition ([man][sx-man-desc]).
- The default sysext image policy accepts unsigned images: `root=verity+signed+encrypted+unprotected+absent:usr=…` ([man][sx-man-policy], [image-policy.c][ip-sysext]). A stricter policy is applied by default only to images from the ESP in the initrd ([sysext.c][sx-pick-policy]).
- To require signatures, the appliance passes `--image-policy=root=signed+absent:usr=signed+absent` through a drop-in on `systemd-sysext.service` (analysis).
- The signature is checked by the kernel first, then in userspace against `*.crt` in `verity.d/`: `/etc/verity.d`, `/run/verity.d`, `/usr/local/lib/verity.d` and `/usr/lib/verity.d` ([dissect-image.c][di-userspace], [dissect-image.c][di-kernel-first]). sysext allows the userspace check ([sysext.c][sx-userspace]).
- So the project certificate can sit in `/usr/lib/verity.d/` in the signed base image. Whether Debian's kernel has the verity-signature keyring options is **[unverified]**. The userspace path doesn't depend on it.
- `systemd-repart --make-ddi=sysext` with a key and certificate built a three-partition DDI from a directory tree, without root: erofs root, verity hash and verity signature **[tested]**.
  - The signature partition holds JSON with `rootHash`, `certificateFingerprint` and a PKCS#7 `signature`.
  - The image was 75 MiB uncompressed and 48 MiB with `Compression=lz4hc`, against a 39 MiB `.deb`.
- Checks an installer can run without root before linking an image **[tested]**:
  1. `systemd-dissect --validate --image-policy=…` checks the partition layout against the policy and "requires no privileges" ([man][dis-validate]). It rejected an unsigned image under the strict policy and a truncated one, but passed an image with one flipped data byte, because it does not set up verity.
  2. `openssl cms -verify` of the signature over the hex root hash, with the project certificate. It failed with another certificate.
  3. `veritysetup verify` of the data partition against the hash partition and the root hash. It caught the flipped byte.

### Building an extension from a `.deb`

- **Flatcar sysext-bakery's Tailscale recipe** ([create.sh][bk-create]):
  - it takes the static tarball, not the `.deb`, and copies `tailscale` and `tailscaled` to `/usr/bin` and the unit to `/usr/lib/systemd/system`;
  - it rewrites the unit's `/usr/sbin` path;
  - it starts the daemon with a `multi-user.target.d` drop-in containing `Upholds=tailscaled.service` ([drop-in][bk-upholds]);
  - it copies `/etc/default/tailscaled` from `/usr/share` at boot with tmpfiles, because the unit needs it ([tmpfiles][bk-tmpfiles]);
  - it tells networkd to leave `tailscale*` tun links unmanaged ([.network][bk-network]).
- **The bakery's metadata** is `ID=_any` by default, or the OS's ID plus `SYSEXT_LEVEL=1.0`, plus `ARCHITECTURE` and optionally `EXTENSION_RELOAD_MANAGER=1`. Images are squashfs or erofs ([generate.sh][bk-generate], [generate.sh][bk-mkfs]).
- **The bakery's updates** use a sysupdate transfer with `Verify=false` that keeps three versions under `/opt/extensions` and a `CurrentSymlink` in `/etc/extensions` ([sysupdate.conf.tmpl][bk-sysupdate]).
- **The `.deb` itself** (Tailscale 1.104.6) **[tested]**:
  - **Contents:** `/usr/bin/tailscale` and `/usr/sbin/tailscaled` (static Go binaries), units under `/lib/systemd/system`, and `/etc/default/tailscaled`.
  - **Dependencies:** `Depends: iptables` ([Packages][ts-packages]).
  - **Maintainer scripts** only enable and restart the unit ([postinst][ts-postinst]).
  - **Units outside `/usr`.** Extracting the `.deb` naively puts the units outside `/usr`, where sysext ignores them, so they must be moved to `/usr/lib`. (On Debian 13's merged `/usr`, `/lib` is a symlink into `/usr`.)
- **The unit needs `/etc`.** `tailscaled.service` has `EnvironmentFile=/etc/default/tailscaled` without the `-` that would make it optional ([unit][ts-unit]). A sysext cannot provide that file. My extension ships a drop-in that resets `EnvironmentFile=`, points it at an optional file under `/run`, and sets `PORT` and `FLAGS` **[tested: built and inspected; not booted]**.
- **mkosi can build extensions against the exact base image.**
  - `Format=sysext` with `BaseTrees=` set to the release image and `Overlay=yes` outputs only what changed against it ([mkosi man][mk-format], [Overlay][mk-overlay], [BaseTrees][mk-basetrees]).
  - Packages are installed with apt, so maintainer scripts run at build time and dependencies resolve against the shipped image.
  - The base image must keep its package metadata (`CleanPackageMetadata=no`).
  - `Verity=`, `VerityKey=` and `VerityCertificate=` sign it ([mkosi man][mk-verity]).
  - Debian 13 has mkosi 25.3 ([madison][deb-madison-tools]).
  - **Analysis:** use this for components with Debian dependencies. For a static binary like Tailscale, unpacking the vendor `.deb` as above is smaller and avoids pulling in `iptables`.

### Units shipped in extensions

- The man page says sysexts "are not suitable for shipping system services", and recommends portable services ([man][sx-man-services]). It also offers `EXTENSION_RELOAD_MANAGER=1`, which makes sysext reload the service manager after merging ([man][sx-man-reload], [sysext.c][sx-need-reload]).
- Flatcar and the bakery ship services in sysexts anyway, started with `Upholds=` drop-ins ([drop-in][bk-upholds]).
- Upstream v262 adds `EXTENSION_RESTART_UNITS=` and `EXTENSION_RELOAD_OR_RESTART_UNITS=`, and asks extensions to ship `.wants/` or `.upholds/` symlinks so the unit starts at boot ([v262 man][sx262-restart]). Debian 13 doesn't have this.
- **Analysis:** extensions should not enable their own services. The HAL plugin starts the daemon itself, at the right moment (see "Marking a component broken"), with `EXTENSION_RELOAD_MANAGER=1` set so the unit is known.

## confext and portable services

- **confext** overlays `/etc` the same way, from `/run/confexts/`, `/var/lib/confexts/` and other places. Merging one makes `/etc/` read-only unless mutable mode is on ([man][sx-man-confext]).
  - The ADR generates configs at boot, and the HAL plugin can put its generated settings in `/run`.
  - A read-only `/etc` overlay buys nothing here and complicates the generated configs (analysis).
  - Static unit tweaks fit in `/usr/lib/systemd/system/*.d/` inside the sysext.
- **Portable services** attach a unit from an image and run it with `RootImage=` under a profile.
  - The `default` profile sets `PrivateDevices=yes` and `PrivateUsers=yes` ([default][pt-default]). That blocks `/dev/net/tun` and host-namespace `CAP_NET_ADMIN`, which `tailscaled` needs.
  - Only the `trusted` profile, which bind-mounts all of `/run`, would do ([trusted][pt-trusted]). That gives up the isolation that is the reason to choose portable services, and adds `systemd-portabled` from `systemd-container` **[tested: package contents]**.
  - **Analysis:** keep portable services as a later option for third-party daemons that can be sandboxed. Not for Tailscale.

## Detecting a component that fails to load, and marking it broken

**What boot counting covers.**
- systemd-boot counts tries per boot entry. `systemd-bless-boot.service` marks the entry good once `boot-complete.target` is reached, and units that must pass are ordered before that target ([boot assessment][ba-target]).
- Boot counting judges the image. It can't tell which plugin broke a boot, and every image boots with the same plugins from `/var`. A plugin that hangs boot would therefore make the new image fall back, and then break the old image too (analysis).

**systemd's own suggestion.**
- "To support additional components that shall only run on boot success, simply wrap them in a unit and order them after `boot-complete.target`" ([boot assessment][ba-after]).
- Applied here: plugin daemons start after the image has been judged healthy, so a plugin can't cause a fallback. The ADR's health check (core runs, firewall loaded, three minutes up, traffic flows) judges the image without plugins.

**What is still not covered** (analysis):
- **Merge-time failure.** One bad image aborts the merge, so every plugin is missing on that boot, though the core is fine.
- **Start-time failure.** The daemon crashes or exits: `Restart=` gives up and the unit is failed.
- **Box-level failure after `boot-complete.target`.** A panic or hang. The image is already blessed, so the same plugin starts again on every boot.

**Proposed trial scheme** (analysis; it mirrors the "tries left / tries done" counters of boot assessment and `systemd.v`, but in a state file the core owns):
1. **Store and state.** Components live in `/var/lib/<core>/components/<SYSEXT_LEVEL>/NAME_VERSION_ARCH.raw`. A state file records each one as `trial`, `good` or `broken`, with an attempt count.
2. **Select at boot.** A oneshot unit, ordered `After=local-fs.target` and `Before=systemd-sysext.service` with `DefaultDependencies=no`:
   - for each enabled plugin, it picks the newest version for the booted image's level that isn't `broken`;
   - if that version is a `trial` with an attempt already recorded and never marked `good`, it marks it `broken` and picks the previous `good` version instead;
   - otherwise it records the attempt and fsyncs before going on;
   - it symlinks the chosen image as `/run/extensions/NAME.raw`. The symlink name matches `extension-release.NAME`, which a versioned file name would not.
3. **Recover from a failed merge.** A drop-in gives `systemd-sysext.service` an `OnFailure=` unit. It removes the `trial` links (or every link, if none is on trial), marks the culprit `broken`, and runs `systemd-sysext refresh` again. So one bad image costs one component, not all of them.
4. **Health check.** After `boot-complete.target`, the HAL plugin starts its daemons. A component is `good` when its own check passes: for Tailscale, the daemon reaches its running state over its local API and stays up for a few minutes. If it fails, it is `broken`, reported, and left unlinked on the next boot.
5. **Hangs and panics.** A hardware watchdog (`RuntimeWatchdogSec=`) reboots a hung box. The next boot finds the trial attempt and marks the component broken.
6. **Never on the same boot as an image trial.** On the first boot of a new image, components start only after that image is blessed, and no component version changes on the same boot (analysis).

## Tailscale, WireGuard and the appliance's nftables rules

### What Tailscale's netfilter modes do

- **The flag.** `--netfilter-mode` is `off`, `nodivert` or `on`, and defaults to `on`. With `off` or `nodivert`, "it is your responsibility to configure the firewall securely" ([KB][kb-up]; [source][ts-modes]).
- **iptables or nftables.**
  - With no preference set, tailscaled uses iptables when the `iptables` binary is found, and falls back to nftables when it isn't ([detector.go][ts-detector]).
  - `TS_DEBUG_FIREWALL_MODE` forces a choice, but Tailscale calls it "a temporary measure" ([KB][kb-fwmode]).
  - The `.deb` depends on `iptables` ([Packages][ts-packages]), so an apt-built extension would select the iptables backend.
- **Test setup** **[tested]**: tailscaled 1.104.6 in an unprivileged network namespace, logged in to a local Headscale 0.29.7 control server. It doesn't apply firewall rules until it is running. The namespace already had the appliance's `table inet wrenway`, with `input` and `forward` base chains at priority `filter` and policy `drop`.
  - **`on`, iptables found** (the host's iptables-nft): tables `ip filter`, `ip nat`, `ip6 filter`, `ip6 nat`, `ip mangle` and `ip6 mangle`, all marked "managed by iptables-nft, do not touch!".
  - **`on`, no iptables:** the same tables through nftables.
    - `INPUT` and `FORWARD` base chains at priority `filter`, policy accept, jumping to `ts-input` and `ts-forward`; a NAT `POSTROUTING` jumping to `ts-postrouting`;
    - `ts-input` accepts `tailscale0`, accepts UDP 41641, and drops `100.64.0.0/10` arriving on other interfaces;
    - `ts-forward` marks traffic from `tailscale0` with `0x40000` and accepts it;
    - `ts-postrouting` masquerades marked traffic.
    - In source: `AddChains` creates or reuses tables named `filter` and `nat` ([nftables_runner.go][ts-addchains]).
  - **P4 holds against real Tailscale rules.** Three UDP probes to port 41641 from a peer namespace were counted as accepted by `ts-input`, then reached `inet wrenway input` and its `drop` policy (cf. [P4][p4]).
  - **`nodivert`:** the same `ts-*` chains in `ip filter` and `ip nat`, with empty base chains. `nft add rule inet wrenway input jump ts-input` failed with "No such file or directory": a chain in another table can't be a jump target.
  - **`off`:** no tables at all. The policy-routing rules were still added: prefs 5210, 5230 and 5250 on fwmark `0x80000/0xff0000`, and pref 5270 to table 52.
  - **Cleanup:** after stopping the daemon and running `tailscaled --cleanup` (the unit's `ExecStopPost=`), the `ts-*` chains and jumps were gone. Empty policy-accept base chains and the ip rules stayed.
- **Marks and rule numbers.** The fwmark mask `0xff0000`, subnet-route mark `0x40000` and bypass mark `0x80000` are constants ([tsconst][ts-marks]). Rule priorities are offsets from a base of 5200 ([router_linux.go][ts-prefbase], [router_linux.go][ts-iprules]).
- **networkd.**
  - systemd-networkd removes foreign routing-policy rules by default (`ManageForeignRoutingPolicyRules=yes`, [networkd.conf][nd-foreign]).
  - Tailscale's rules carry `proto unspec` **[tested]**. It watches for deleted rules and restores them: "somebody (likely systemd-networkd) deleted ip rules; restoring Tailscale's" ([router_linux.go][ts-rule-restore]).

### What the HAL should do (analysis)

- **Ownership.** The HAL stays the only writer of netfilter. The Tailscale HAL plugin runs `tailscale up --netfilter-mode=off --accept-dns=false`. DNS stays with the HAL's resolver. The plugin hands the HAL declarative rules through the plugin contract (open question in #16 and #31):
  - accept `tailscale0` traffic for the access groups the owner allows;
  - drop `100.64.0.0/10` arriving on other interfaces;
  - masquerade subnet-route traffic, if the owner advertises routes with SNAT;
  - optionally accept UDP 41641 on the WAN for direct connections.
- **Why not `on`.** Tailscale's `on` rules are a useful template ([KB][kb-up]), but don't use the mode: its accepts can't override the HAL's drops, and its policy-accept base chains are noise.
- **Why not `nodivert`.** It only helps a HAL that writes iptables-style `ip filter` tables.
- **Reserved resources.** The HAL reserves fwmark bits `0xff0000`, rule prefs 5200–5299 and table 52 for Tailscale. It configures networkd with `ManageForeignRoutingPolicyRules=no`, or at least leaves `tailscale*` links unmanaged as the bakery does, so the two don't fight.
- **Don't ship `iptables` in the extension.** Unpack the static binaries, or give tailscaled a `PATH` without it. Then, if a mode other than `off` is ever set, it uses nftables and not a second backend.

### WireGuard

- WireGuard is in the kernel. systemd-networkd has a `[WireGuard]` netdev section ([systemd.netdev][nd-wg]), which the HAL already drives.
- So a WireGuard plugin needs a HAL plugin and no OS component (analysis).
- `wg-quick` is the exception to avoid. For a default route it adds its own `wg-quick-IFACE` table with raw and mangle chains at priorities -300 and -150, plus fwmark rules ([linux.bash][wg-quick]).

## How others handle third-party OS components

| System | Where third-party OS components go | Survives OS updates by | Firewall ownership |
|---|---|---|---|
| **Flatcar** | sysexts. "Official" ones built per release; community ones from the bakery ([docs][fc-docs]) | Updater fetches each enabled extension for `NEXT_VERSION` before the update completes, fails the update if it can't, keeps the current version's image ([flatcar-postinst][fc-postinst]). Static extensions use `SYSEXT_LEVEL=1.0` instead ([docs][fc-docs]) | Not covered by the docs read |
| **TrueNAS** | Third-party software as apps (containers). NVIDIA drivers as a sysext shipped *inside* the image and enabled by a symlink into `/run/extensions` plus `systemd-sysext refresh` ([nvidia.py][tn-nvidia]). `apt` and `dpkg` are made non-executable ([disable-rootfs-protection][tn-apt]) | Sysext is part of the image | Not applicable |
| **Home Assistant OS** | Apps (formerly add-ons) are containers on the data partition. System slots are read-only and A/B, with RAUC ([partition docs][ha-partition], [OS docs][ha-os]). Tailscale app runs with `host_network`, `NET_ADMIN` and `/dev/net/tun` ([config.yaml][ha-ts]) | Containers live on `/mnt/data`, outside the slots | Each app writes its own; the Tailscale app adds iptables rules from its own scripts ([mss-clamping][ha-ts-fw]) |
| **Fedora CoreOS** | Prefers containers. Package layering with `rpm-ostree install` for things "harder to containerize", naming "drivers or VPN software" ([docs][fcos-ext]) | Layered packages "are persistent across upgrades, rebases, and deploys"; each change makes a new deployment that applies on reboot ([rpm-ostree][rpmostree], [docs][fcos-ext]) | Not covered by the docs read |
| **OPNsense** | Plugins are FreeBSD packages installed into the writable system. The Tailscale plugin depends on the `tailscale` port ([Makefile][opn-mk]) | A writable system: plugins are packages, not images ([Makefile][opn-mk]) | The plugin registers `tailscale0` as an assignable device ([tailscale.inc][opn-inc]); the owner's rules stay in OPNsense's own ruleset |
| **UniFi OS** | No mechanism. A community package keeps a script on persistent `/data` and reinstalls Tailscale with apt after each firmware update ([README][udm-readme], [on-boot.sh][udm-onboot]) | Reinstalling after the update | Tailscale itself special-cases UniFi's policy routing ([router_linux.go][ts-iprules]) |

**Lessons (analysis):**
- The two appliances closest to ours, Flatcar and TrueNAS, both use sysext. TrueNAS also uses the runtime symlink into `/run/extensions`.
- Flatcar's updater fetching extensions for the next version before switching is the pattern for SYSEXT_LEVEL changes.
- Home Assistant and Fedora CoreOS steer to containers. For a VPN daemon that owns a tun device and policy routing, containers add a runtime and give little isolation.

## Recommendation

**Use signed sysext images, chosen at each boot by a small selector of our own, with plugin daemons started only after the image is judged healthy, and with the HAL as the only writer of netfilter.**

1. **Format.**
   - Each plugin OS component is a signed verity DDI (`systemd-repart --make-ddi=sysext`, or mkosi `Format=sysext`) with content only under `/usr`.
   - Its `extension-release.NAME` carries `ID=<our ID>`, `SYSEXT_LEVEL=<our level>`, `ARCHITECTURE=` and `EXTENSION_RELOAD_MANAGER=1`.
   - Static vendor binaries are unpacked from the vendor `.deb`. Components with Debian dependencies are built by mkosi with `BaseTrees=` set to the release image and `Overlay=yes`.
2. **Matching.** The image's `os-release` sets `SYSEXT_LEVEL`, bumped only when the ABI changes, for example on a new Debian release. Don't match on `VERSION_ID`.
3. **Storage and selection.**
   - Images live in a store per level on `/var`, never directly in `/var/lib/extensions`.
   - The early selector links each enabled component's chosen version into `/run/extensions/NAME.raw`, following the trial scheme above. An `OnFailure=` recovery on `systemd-sysext.service` keeps one bad image from removing all plugins.
4. **Trust.**
   - A drop-in on `systemd-sysext.service` passes a signed-only `--image-policy`, and the project certificate ships in `/usr/lib/verity.d/`.
   - Before linking, the installer runs the three unprivileged checks above.
   - It also rejects images that shadow base-image files or contain anything outside `/usr`.
   - How third-party plugin keys are enrolled is for #31.
5. **Lifecycle.**
   - Extensions don't enable their own units. HAL plugins start their daemons after `boot-complete.target`.
   - Each new component version gets one trial and is marked `good` or `broken`. The owner sees broken components and can retry.
6. **Updates.**
   - Component updates use a sysupdate component per plugin (`/usr/lib/sysupdate.NAME.d/`, `-C NAME`) with `InstancesMax=2` and `Verify=yes`, or the core's own downloader ([sysupdate.d][su-instances], [sysupdate][su-component]).
   - Before an image update that changes `SYSEXT_LEVEL`, the core fetches every enabled component for the new level. It keeps the old level's versions until the new image is kept, so fallback still works.
   - If a component is missing for the new level, the owner decides whether to update anyway (#31).
7. **Firewall.**
   - Tailscale runs with `--netfilter-mode=off` and `--accept-dns=false`, and its HAL plugin gives the equivalent rules to the HAL.
   - The HAL reserves Tailscale's fwmark bits, rule prefs and table 52, and keeps networkd from deleting its rules.
   - WireGuard needs no OS component.

**Consequence for ADR 0001.** The line "OS packages can't be added at run time, so plugins must ship some other way" can become: "Plugins ship OS components as signed system extension images on the data partition, matched to the image by `SYSEXT_LEVEL`."

## Open questions

- Where `/var` and the per-slot configuration live on the disk: one data partition, or a partition per slot plus a shared one. ADR 0001 implies but doesn't name them.
- Whether Debian's kernel accepts verity root-hash signatures from a key we enroll, which would let us set `dm_verity.require_signatures=1`. **[unverified]**
- How a plugin's firewall rules enter the HAL: declarative per area, like the primitive hooks in #16, or a reserved sub-chain. This is the "which side declares the hooks" question in #16 and #31.
- Third-party plugins: whose keys are trusted, and whether unsigned components are ever allowed.
- Booting the extension end to end in the VM lab (#30 or a prototype): merge, unit reload, the `/run` environment drop-in, and the trial and recovery units. Everything here was tested piecewise, without booting a full image.

## How the experiments were run

All of these ran as an unprivileged user, without changing the host:

- **systemd 257.13.** Debian 13's `systemd`, `systemd-container`, `systemd-repart`, `erofs-utils`, `squashfs-tools`, `cryptsetup-bin` and their libraries were unpacked into a scratch root, checked against the SHA-256 sums in the trixie `Packages` index (the index's own signature was not checked).
  - Each test ran under `unshare -rmpf` with `chroot` into that root.
  - A fake `/usr/lib/os-release` played the appliance, and directory extensions played components.
  - The merged `/usr` was inspected from inside the namespace.
- **The DDI** was built by `systemd-repart --make-ddi=sysext --offline=yes` with a throwaway key and certificate.
- **Tailscale 1.104.6** came from `pkgs.tailscale.com` (SHA-256 `193acb9d…3e`) and ran under `unshare -rnm`, next to Headscale 0.29.7 (checksum verified).
  - A veth pair led to a second namespace that sent the UDP probes.
  - `PATH` hid or exposed `iptables` to switch backends.

## Sources

systemd v257.13 (Debian 13 ships 257.13-1~deb13u1):

[deb-systemd]: https://packages.debian.org/trixie/systemd
[sx-man-desc]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L48-L95
[sx-man-additive]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L77-L79
[sx-man-dirs]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L97-L108
[sx-man-services]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L110-L121
[sx-man-basic]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L121-L125
[sx-man-enable]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L127-L130
[sx-man-match]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L132-L142
[sx-man-reload]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L143-L146
[sx-man-confext]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L154-L174
[sx-man-refresh]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L314-L323
[sx-man-policy]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysext.xml#L368-L379
[sx-unit]: https://github.com/systemd/systemd/blob/v257.13/units/systemd-sysext.service#L14-L31
[osr-match]: https://github.com/systemd/systemd/blob/v257.13/man/os-release.xml#L105-L127
[eu-validate]: https://github.com/systemd/systemd/blob/v257.13/src/shared/extension-util.c#L58-L131
[eu-validate-v257]: https://github.com/systemd/systemd/blob/v257/src/shared/extension-util.c#L80-L84
[eu-forbidden]: https://github.com/systemd/systemd/blob/v257.13/src/shared/extension-util.c#L163-L177
[sx-ignored]: https://github.com/systemd/systemd/blob/v257.13/src/sysext/sysext.c#L1804-L1820
[sx-nosuitable]: https://github.com/systemd/systemd/blob/v257.13/src/sysext/sysext.c#L1843
[sx-meta-abort]: https://github.com/systemd/systemd/blob/v257.13/src/sysext/sysext.c#L2022-L2047
[sx-merge-errors]: https://github.com/systemd/systemd/blob/v257.13/src/sysext/sysext.c#L1737-L1794
[sx-pick-policy]: https://github.com/systemd/systemd/blob/v257.13/src/sysext/sysext.c#L1607-L1630
[sx-userspace]: https://github.com/systemd/systemd/blob/v257.13/src/sysext/sysext.c#L1735
[sx-need-reload]: https://github.com/systemd/systemd/blob/v257.13/src/sysext/sysext.c#L206-L270
[ip-sysext]: https://github.com/systemd/systemd/blob/v257.13/src/shared/image-policy.c#L795-L815
[di-userspace]: https://github.com/systemd/systemd/blob/v257.13/src/shared/dissect-image.c#L2603-L2660
[di-kernel-first]: https://github.com/systemd/systemd/blob/v257.13/src/shared/dissect-image.c#L2708-L2771
[di-vpick]: https://github.com/systemd/systemd/blob/v257.13/src/shared/discover-image.c#L646-L700
[di-symlink]: https://github.com/systemd/systemd/blob/v257.13/src/shared/discover-image.c#L622-L628
[vpick-order]: https://github.com/systemd/systemd/blob/v257.13/src/shared/vpick.c#L405-L440
[sv-man]: https://github.com/systemd/systemd/blob/v257.13/man/systemd.v.xml#L25-L120
[dis-validate]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-dissect.xml#L338-L349
[su-instances]: https://github.com/systemd/systemd/blob/v257.13/man/sysupdate.d.xml#L798-L860
[su-component]: https://github.com/systemd/systemd/blob/v257.13/man/systemd-sysupdate.xml#L183-L220
[ba-target]: https://github.com/systemd/systemd/blob/v257.13/docs/AUTOMATIC_BOOT_ASSESSMENT.md#L36-L60
[ba-after]: https://github.com/systemd/systemd/blob/v257.13/docs/AUTOMATIC_BOOT_ASSESSMENT.md#L196-L206
[nd-foreign]: https://github.com/systemd/systemd/blob/v257.13/man/networkd.conf.xml#L75-L84
[nd-wg]: https://github.com/systemd/systemd/blob/v257.13/man/systemd.netdev.xml#L1925
[pt-default]: https://github.com/systemd/systemd/blob/v257.13/src/portable/profile/default/service.conf#L11-L16
[pt-trusted]: https://github.com/systemd/systemd/blob/v257.13/src/portable/profile/trusted/service.conf#L6

systemd v262 (upstream, not in Debian 13):

[sx262-restart]: https://github.com/systemd/systemd/blob/v262/man/systemd-sysext.xml#L176-L191
[sx262-meta-abort]: https://github.com/systemd/systemd/blob/v262/src/sysext/sysext.c#L2641-L2661

mkosi v25.3 (the version in Debian 13):

[mk-format]: https://github.com/systemd/mkosi/blob/v25.3/mkosi/resources/man/mkosi.1.md?plain=1#L513-L522
[mk-overlay]: https://github.com/systemd/mkosi/blob/v25.3/mkosi/resources/man/mkosi.1.md?plain=1#L633-L641
[mk-basetrees]: https://github.com/systemd/mkosi/blob/v25.3/mkosi/resources/man/mkosi.1.md?plain=1#L743-L750
[mk-verity]: https://github.com/systemd/mkosi/blob/v25.3/mkosi/resources/man/mkosi.1.md?plain=1#L1142-L1167
[deb-madison-tools]: https://qa.debian.org/madison.php?package=mkosi&s=trixie

Tailscale v1.104.6:

[ts-packages]: https://pkgs.tailscale.com/stable/debian/dists/trixie/main/binary-amd64/Packages
[ts-postinst]: https://github.com/tailscale/tailscale/blob/v1.104.6/release/deb/debian.postinst.sh
[ts-unit]: https://github.com/tailscale/tailscale/blob/v1.104.6/cmd/tailscaled/tailscaled.service#L8-L10
[ts-modes]: https://github.com/tailscale/tailscale/blob/v1.104.6/types/preftype/netfiltermode.go#L16-L20
[ts-detector]: https://github.com/tailscale/tailscale/blob/v1.104.6/util/linuxfw/detector.go#L34-L75
[ts-addchains]: https://github.com/tailscale/tailscale/blob/v1.104.6/util/linuxfw/nftables_runner.go#L931-L980
[ts-marks]: https://github.com/tailscale/tailscale/blob/v1.104.6/tsconst/linuxfw.go#L31-L42
[ts-prefbase]: https://github.com/tailscale/tailscale/blob/v1.104.6/wgengine/router/osrouter/router_linux.go#L141
[ts-iprules]: https://github.com/tailscale/tailscale/blob/v1.104.6/wgengine/router/osrouter/router_linux.go#L1594-L1655
[ts-rule-restore]: https://github.com/tailscale/tailscale/blob/v1.104.6/wgengine/router/osrouter/router_linux.go#L332-L367
[kb-up]: https://tailscale.com/kb/1241/tailscale-up
[kb-fwmode]: https://tailscale.com/kb/1294/firewall-mode

Flatcar:

[fc-docs]: https://www.flatcar.org/docs/latest/provisioning/sysext/
[fc-postinst]: https://github.com/flatcar/update_engine/blob/f23d6ea848ffe2c8721bc49d2a9f77f4de038ad2/flatcar-postinst#L189-L240
[bk-create]: https://github.com/flatcar/sysext-bakery/blob/b00022e0be099b996e46bb7e49a8fe9a85c19566/tailscale.sysext/create.sh#L14-L35
[bk-upholds]: https://github.com/flatcar/sysext-bakery/blob/b00022e0be099b996e46bb7e49a8fe9a85c19566/tailscale.sysext/files/usr/lib/systemd/system/multi-user.target.d/10-tailscale.conf
[bk-tmpfiles]: https://github.com/flatcar/sysext-bakery/blob/b00022e0be099b996e46bb7e49a8fe9a85c19566/tailscale.sysext/files/usr/lib/tmpfiles.d/10-tailscale.conf
[bk-network]: https://github.com/flatcar/sysext-bakery/blob/b00022e0be099b996e46bb7e49a8fe9a85c19566/tailscale.sysext/files/usr/lib/systemd/network/50-tailscale.network
[bk-generate]: https://github.com/flatcar/sysext-bakery/blob/b00022e0be099b996e46bb7e49a8fe9a85c19566/lib/generate.sh#L61-L77
[bk-mkfs]: https://github.com/flatcar/sysext-bakery/blob/b00022e0be099b996e46bb7e49a8fe9a85c19566/lib/generate.sh#L126-L136
[bk-sysupdate]: https://github.com/flatcar/sysext-bakery/blob/b00022e0be099b996e46bb7e49a8fe9a85c19566/lib/sysupdate.conf.tmpl

Others:

[tn-nvidia]: https://github.com/truenas/middleware/blob/c85d94b7d2fdcc6e84ca9a1c9b212f8c924f74b4/src/middlewared/middlewared/plugins/system_advanced/nvidia.py#L37-L52
[tn-apt]: https://github.com/truenas/middleware/blob/c85d94b7d2fdcc6e84ca9a1c9b212f8c924f74b4/src/freenas/usr/local/libexec/disable-rootfs-protection#L17-L89
[ha-partition]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/operating-system/partition.md?plain=1#L45-L51
[ha-os]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/operating-system.md?plain=1#L8-L25
[ha-ts]: https://github.com/hassio-addons/addon-tailscale/blob/d0e5bf4ff96aa7e5cd0d4343bf518c91752975fc/tailscale/config.yaml#L18-L25
[ha-ts-fw]: https://github.com/hassio-addons/addon-tailscale/blob/d0e5bf4ff96aa7e5cd0d4343bf518c91752975fc/tailscale/rootfs/etc/s6-overlay/s6-rc.d/mss-clamping/run#L33
[fcos-ext]: https://github.com/coreos/fedora-coreos-docs/blob/e3e27608d9f754af67a304e89820ab43c66119c7/modules/ROOT/pages/os-extensions.adoc?plain=1#L3-L10
[rpmostree]: https://github.com/coreos/rpm-ostree/blob/v2026.3/docs/administrator-handbook.md?plain=1#L55-L60
[opn-mk]: https://github.com/opnsense/plugins/blob/ef88dd28921c0429ceec665c9bb3eb7d965f4a4b/security/tailscale/Makefile#L1-L4
[opn-inc]: https://github.com/opnsense/plugins/blob/ef88dd28921c0429ceec665c9bb3eb7d965f4a4b/security/tailscale/src/etc/inc/plugins.inc.d/tailscale.inc#L56-L60
[udm-readme]: https://github.com/SierraSoftworks/tailscale-udm/blob/a508d5d89e059d79cb188d6584c587479d1f77fe/README.md?plain=1#L71-L85
[udm-onboot]: https://github.com/SierraSoftworks/tailscale-udm/blob/a508d5d89e059d79cb188d6584c587479d1f77fe/package/on-boot.sh#L4-L14
[wg-quick]: https://git.zx2c4.com/wireguard-tools/tree/src/wg-quick/linux.bash?h=v1.0.20260223#n213

This project:

[adr-0001]: ../adr/0001-debian-ab-images-for-the-first-platform.md
[p4]: https://github.com/aquamoth/wrenway/blob/research/hal-prior-art/docs/research/hal-prior-art.md#p4-an-accept-in-one-table-does-not-override-a-drop-in-another
