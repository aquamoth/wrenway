# How pfSense and OPNsense publish, install, update and remove plugins

Research date: 2026-12-23. Ticket: [#374](https://github.com/aquamoth/wrenway/issues/374).

**Question.** What happens in a plugin's life on pfSense and OPNsense, from its build to its removal, and through a system upgrade and a restore? What should Wrenway copy, what should it avoid, and what does its design already answer? How their plugins reach into the system was a study of its own ([#32](https://github.com/aquamoth/wrenway/issues/32)).

**How to read this.** Every claim about another system carries a mark:

- **[from source]**: read in the project's code.
- **[from docs]**: from its documentation, website or release notes.
- **[from users]**: a forum thread or an issue, so one person's account. Some are by the project's own developers, and say so.
- **[unverified]**: no primary source found.
- "Analysis" is our own inference.

None of the systems was run. The claims the conclusions rest on were checked a second time against their sources, and what the check corrected is corrected here.

**What was read.**

- pfSense: `pfsense/pfsense` at `9363ac5b` and `pfsense/FreeBSD-ports` on `devel`. The public repository has no release branch newer than 2.7.2, so 2.8, 2.9 and 26.x may differ. Its issue tracker now needs a login, so its issue numbers come from the release notes.
- OPNsense: `core` at `6279452`, `plugins` at `deb9d4f`, `update` at `c84dbe0`, `tools` at `277bffa`, `docs` at `585979b` and `changelog` at `beba5f9`. These are development branches, slightly ahead of 26.7.
- For comparison: Home Assistant OS and Flatcar, which update as images as Wrenway does, and in passing systemd 257, TrueNAS, Synology and OpenWrt.
- Links into `main`, `master` and `devel` move, so line numbers there will drift.

"The proposal" is [`docs/design/plugins.md`](../design/plugins.md) and ADR 0017, *A plugin runs in a root folder of its own, not as a system extension*, as written for [#375](https://github.com/aquamoth/wrenway/issues/375).

## Answer

**Copy their life cycle's bookkeeping, not their packages.** OPNsense's list of wanted plugins in the configuration is the best idea in either system. The worst one is shared by both: plugins live in the same package database and file tree as the system, so an update of either can break the other. The proposal takes the first and avoids the second. The evidence supports it, with one real gap: **nothing checks, before Wrenway itself is upgraded, that every installed plugin will still work.**

### Copy

1. **The configuration says which plugins there are; the disk only follows** (OPNsense). Comparing wanted, installed and offered gives every state an owner needs to see. The proposal has this, and its state table says the same in plainer words.
2. **One signed index from the project, and mirrors that need no trust** (both). The proposal has this, and signs each plugin as well.
3. **Settings declared in a file and drawn by the core** (OPNsense's models and forms, pfSense's XML pages, Home Assistant's `schema`). The proposal has this.
4. **Prepare the plugins for the new system before switching to it** (pfSense Plus on ZFS, Flatcar). The proposal leaves this for later. See the first point under "Evidence against the proposal".
5. **Name the successor of a plugin that is no longer made.** OPNsense writes it in a changelog and in a package text that is never published, so its owners don't see it. The proposal's index carries it and the sheet shows it, which improves on OPNsense and copies nobody.

### Avoid

1. **Two records of the same fact.** pfSense copies a plugin's menus and services into its configuration, and they go stale after upgrades and restores, release after release.
2. **A restore that gives up.** pfSense stops after five rounds without a repository. OPNsense waits for the owner to find a button.
3. **One result for the whole restore.** pfSense ignores each package's own result, and can report success with one missing. Say it per plugin.
4. **Install and remove scripts that run as root.** They also run at updates, so pfSense's "delete my settings when I remove this" becomes "delete them when I update".
5. **Treating "couldn't reach the list" as "no longer offered".** OPNsense shows official plugins as orphaned when its mirror is out of date, and at the lowest tier when it can't be reached. "No longer updated" may only follow from a verified index that says so.
6. **Removing the old version before the new one runs** (Home Assistant).
7. **Needing the internet to start.** Flatcar stops booting when an extension is missing and can't be fetched. A router *is* the internet connection.
8. **A setting taken out of the core without its plugin put in.** OPNsense's firewall pages became a plugin the owner had to know the name of. If a Wrenway feature ever moves out, the upgrade must add its plugin to the configuration.

### What our design already answers

| Their problem | Seen in | What answers it in the proposal |
| --- | --- | --- |
| A plugin's libraries clash with the system's | pfSense, OPNsense | A plugin carries all it needs and uses none of the image's files |
| Plugins blocking or breaking a system upgrade | OPNsense, pfSense | The image is replaced whole; plugins live on `/var` |
| Going back a system version must bring back the plugins that fit | solved by Flatcar and pfSense Plus on ZFS | A plugin version that either slot's configuration runs is kept |
| An update that won't start, with nothing to return to | Home Assistant | One minute's trial, then the version before is started again |
| A restore without its plugins | pfSense, OPNsense | The router fetches them one by one until it has them all, and says "Waiting for the internet" |
| Settings and files left after removal | pfSense, OPNsense | Remove erases both. A plugin can write in one directory only, so nothing is scattered |
| Menus that go stale | pfSense | Nothing is copied; the core draws the page from the plugin's manifest |
| One bad plugin takes the others down | sysext on systemd 257 | Each plugin has a folder of its own ([ADR 0017's reasons](#systemd-257-and-debian-13)) |
| Plugin code in the web UI's own session | pfSense, OPNsense, OpenWrt | No plugin's code runs in the browser |
| Unsigned sources | Home Assistant, Synology, some OPNsense repositories | Only the project's keys are accepted, and the file is checked again at every start |
| An owner can't tell official from community | OPNsense's tiers | One publisher at first, so there is nothing to tell apart |

### Evidence against the proposal

In order of weight. None of it argues for another runtime; most of it concerns moments the proposal doesn't mention.

**Since this was written the proposal took in 1, 3 and 4:** the check before an upgrade is due with the first Wrenway that drops an interface version, stored settings are never dropped, and a rollback erases nothing. It answers 2 with a rule instead of a copy: a version leaves its data readable to the versions before it.

1. **No check before Wrenway is upgraded.** The proposal fetches a plugin that fits *after* the upgrade, and lists the earlier check under "Left for later". Flatcar does the opposite: it fetches every extension for the new version first, and without them there is no upgrade. pfSense drops packages in the middle of an upgrade without naming them, OPNsense's check before a major upgrade doesn't look at plugins, and owners complain about both. While plugin interface 1 is the only one there is nothing to check, so waiting is safe **for now**. The check should come with the first Wrenway version that drops an interface, not after it: a plugin may be the VPN the owner is connected through. It should name the plugins that would stop, and fetch the versions that fit while the old version still routes.
2. **Going back brings back the program, not its data.** The trial starts the version before, on data the new version may have converted. The same happens when Wrenway goes back to a slot that runs an older plugin. TrueNAS takes a snapshot of an app's data before an upgrade for this reason. A copy of the plugin's one data directory, kept until the trial has passed, would close the first case cheaply.
3. **A setting the new version doesn't know is left out without a word.** Home Assistant doesn't update an app by itself when its saved options fail the new version's schema, and TrueNAS has authors ship migrations. Under the proposal a *renamed* setting returns to its default, and for a VPN that can mean another set of access groups. The cheap rule is that a plugin never renames a setting or changes its kind; the trial can't catch it, since the plugin still runs.
4. **Remove erases without offering to keep.** The four pfSense packages read here keep their settings by default, and Synology keeps a package's data. The other way, Home Assistant always deletes an app's private data, credentials included, and both routers' users complain of what is left behind. The proposal's rule is the simpler one and its text says what happens, so it should stand. What needs an answer is a **rollback past a plugin's install or removal**: that too is an install or a removal. Rolling back past a removal returns the settings but not the sign-in, and rolling back past an install would erase the plugin's data without the confirming text.
5. **A plugin's data isn't in the backup.** Home Assistant puts it there. pfSense doesn't, and lists it as a caveat. Signing in again is fair for Tailscale, but not for a plugin whose data can't be made again. Such a plugin will need more than this rule.
6. **A closed door gets side doors.** pfSense has no approved way for others to publish, so authors made their own: one package is reinstalled from GitHub after every upgrade, and another runs its own signed repository that outranks the official one. That is no reason to open up in the first version, but it is one to settle the owner-approved keys before anyone needs them.
7. **The appliance survey pointed at sysext.** Flatcar runs official extensions in production, and dm-verity checks every read, where ADR 0017 checks the files at each start. ADR 0017's reasons outweigh that: the check at start already covers the files on disk, which is the hole Home Assistant named when it dropped its signatures. Its other limit is real too: systemd's closest equivalent, portable services, isn't meant for programs that manage the network. ADR 0017 says the same of the first VPN that needs a TUN device.

ADR 0017 says that ties to the system's versions are "what breaks pfSense's and OPNsense's plugins at upgrades". That is about half of it. The other half is registration that drifts from what is installed, which a different package format alone would not have cured. The proposal cures it with the list in the configuration.

### When plugins update by themselves

The proposal leaves this for later. Home Assistant has the best rules to start from: off unless the owner turns it on, wait until a version is a day old, never cross a version marked as breaking, and don't update when the saved settings wouldn't pass.

## Comparison

Sources and marks are in the section on each system.

| | pfSense | OPNsense | Home Assistant OS | Flatcar (official extensions) |
| --- | --- | --- | --- | --- |
| **Package** | FreeBSD `pkg` named `pfSense-pkg-*`, with PHP hooks and XML | FreeBSD `pkg` named `os-*`, with a `src/` tree laid over `/usr/local` | Container image and a `config.yaml` | sysext image, one per OS version |
| **Publish and sign** | Netgate builds and hosts; repository metadata signed, fingerprints in the image | The project builds and hosts; index signed, fingerprints in the image, old keys revoked | Anyone's Git repository; images from a registry. Signature checks removed | Built, hosted and signed with the OS, by its update key |
| **Find** | Available Packages: a search of the official repository | Firmware > Plugins; community plugins behind a link, with a support tier | App store, grouped by repository; the owner can add more | A table in the docs |
| **Install** | A button; refused when the repository has moved to a newer PHP or OS | A button; refused when the system is older than the repository | A button | A name in `/etc/flatcar/enabled-sysext.conf` |
| **Update** | Per package, the same as a reinstall | Only with the system | Per app; by itself if the owner chooses. No automatic way back | Only with the OS |
| **System upgrade** | Upgraded in place; those gone from the repository are dropped. Plus on ZFS prepares a clone first | A complete new package set; no check of plugins; orphans stay | Independent of the OS | Fetched for the new version first; no extension, no upgrade. Goes back with the OS |
| **Remove** | A button. Settings: up to each package, usually kept | A button. Settings and generated files stay; a separate page clears them | Private data always deleted; the configuration folder on request | Take the name out of the file (analysis) |
| **Backup and restore** | Names and settings; packages are fetched at the next boot, five rounds at most | Settings and the plugin list; the owner starts the installation | Settings, data and a version number; the image is fetched | Not looked up |
| **UI** | Menus and services copied into the configuration; XML forms or own PHP pages | Menu, permission, model and form files found by scanning | Options form drawn from the schema; the app's own web page through a proxy | None |
| **Third parties** | Unsupported and warned against, not blocked | Possible by adding a file as root; shown as tier 4 | Built in, with a warning in the docs | A separate, unsigned collection |
| **Complaints** | Updates that break the box; empty list; packages missing after upgrade or restore | Restore without plugins; the hidden resolver; third-party repositories blocking upgrades | No way back to the previous version | All overlays fall with one bad one; three kinds of extension confuse |

## pfSense

### Package and signing

- A package is a FreeBSD port, and the upstream programs are its dependencies ([Developing Packages](https://docs.netgate.com/pfsense/en/latest/development/develop-packages.html)) [from docs]. Beside it, an entry in `config.xml` registers it. The two can drift apart, and many of the bugs below come from that (analysis).
- The install and remove scripts are the same for every package ([directory structure](https://docs.netgate.com/pfsense/en/latest/development/package-directories.html)) [from docs]. They only call [`rc.packages`](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/rc.packages), which exits silently when PHP-FPM isn't running; registration then waits for the next boot [from source].
- [`install_package_xml()`](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/inc/pkg-utils.inc#L795-L982) writes the entry, runs the package's PHP with `eval` in the system's own process, and copies its menus, services and tabs into `config.xml`. There is no sandbox [from source].
- Netgate builds a [fixed list](https://github.com/pfsense/pfsense/blob/9363ac5b/tools/conf/pfPorts/poudriere_bulk) of packages. The repository's metadata is signed on a signing host of its own, with separate release and beta keys ([`builder_defaults.sh`](https://github.com/pfsense/pfsense/blob/9363ac5b/tools/builder_defaults.sh#L295-L314)) [from source].
- The box trusts [fingerprints in its image](https://github.com/pfsense/pfsense/tree/9363ac5b/src/usr/local/share/pfSense/keys/pkg), next to a list of revoked ones, and FreeBSD's own repositories are [turned off](https://github.com/pfsense/pfsense/blob/9363ac5b/src/usr/local/etc/pkg/repos/FreeBSD.conf) [from source].
- `pkg` sends a unique device id by default, with a way to opt out ([`pkg_env()`](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/inc/pkg-utils.inc#L84-L91)) [from source].

### Find, install, update, remove

- The list is a search of the official repository, merged with what is installed ([`get_pkg_info()`](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/inc/pkg-utils.inc#L350-L563)). Packages installed from anywhere else are [left out](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/inc/pkg-utils.inc#L496-L501), so the web UI doesn't show them at all [from source].
- The Installed tab has [two texts for a broken state](https://github.com/pfsense/pfsense/blob/9363ac5b/src/usr/local/www/pkg_mgr_installed.php#L84-L93): "Package is configured, but not installed!" and "Package is installed, but is not available on remote repository!" [from source].
- Install, update and remove start [`pfSense-upgrade`](https://github.com/pfsense/FreeBSD-ports/blob/devel/sysutils/pfSense-upgrade/files/pfSense-upgrade) in the background and the page follows its log. An update is a reinstall ([`pkg_mgr_install.php`](https://github.com/pfsense/pfsense/blob/9363ac5b/src/usr/local/www/pkg_mgr_install.php)) [from source].
- An install is [refused](https://github.com/pfsense/FreeBSD-ports/blob/devel/sysutils/pfSense-upgrade/files/pfSense-upgrade#L2486-L2503) when the repository has a newer major version of PHP or the OS [from source].

### System upgrades

- **CE, and Plus on UFS: in place.** The system and its packages are upgraded by one script across a restart. Any `pfSense-pkg-*` that Netgate's repository no longer has is marked and removed (`pfSense-upgrade`, L1493-1502). The only notice found is a "Scheduling package ... for removal" line in the log [from source]. CE on ZFS takes this path too, since the other one asks for Plus (L1366) [from source].
- **Plus on ZFS: in a clone.** The OS and the packages are upgraded together in a copy of the system, which is started for one boot ([L984-1114](https://github.com/pfsense/FreeBSD-ports/blob/devel/sysutils/pfSense-upgrade/files/pfSense-upgrade#L984-L1114)). The same removal rule applies, and every package is [registered again](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/rc.bootup#L192-L198) at the first boot [from source].
- Since 24.03, errors at that boot can make Plus on ZFS go back by itself ([how it works](https://docs.netgate.com/pfsense/en/latest/backup/zfsbe/how.html)) [from docs]. The packages go back too, since they are in the clone (analysis). CE has no equivalent.
- The docs say upgrades handle packages, yet the "safest practice is to remove all packages" first, as they "are frequently a source of problems" ([preparing](https://docs.netgate.com/pfsense/en/latest/install/upgrade-guide-prepare.html)) [from docs]. Some users skip that without trouble ([thread](https://forum.netgate.com/topic/197595/now-available-pfsense-ce-2-8-0-release/48)) [from users].
- Registration goes wrong release after release: install scripts that didn't run in [2.8.0](https://docs.netgate.com/pfsense/en/latest/releases/2-8-0.html) (#16057), missing installation data in [2.9.0](https://docs.netgate.com/pfsense/en/latest/releases/2-9-0.html) (#16634), outdated registration in [26.10](https://docs.netgate.com/pfsense/en/latest/releases/26-10.html) (#17265) [from docs].

### What removal leaves

- The system removes the menus, services and the registration, and keeps log data on purpose ([`delete_package_xml()`](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/inc/pkg-utils.inc#L984-L1140)). A package's settings are left to the package's own hook [from source].
- **The four packages read all keep their settings by default** [from source]:
  - [pfBlockerNG](https://github.com/pfsense/FreeBSD-ports/blob/devel/net/pfSense-pkg-pfBlockerNG/files/usr/local/pkg/pfblockerng/pfblockerng.inc): a box, on by default. Off, it deletes settings, lists and logs.
  - [WireGuard](https://github.com/pfsense/FreeBSD-ports/blob/devel/net/pfSense-pkg-WireGuard/files/usr/local/pkg/wireguard/includes/wg_install.inc): settings go only when `keep_conf` is `no`.
  - [FreeRADIUS](https://github.com/pfsense/FreeBSD-ports/blob/devel/net/pfSense-pkg-freeradius3/files/usr/local/pkg/freeradiussettings.xml): on by default.
  - Snort: its [install script](https://github.com/pfsense/FreeBSD-ports/blob/devel/security/pfSense-pkg-snort/files/usr/local/pkg/snort/snort_post_install.php) turns keeping on when it is unset. It differs only in that its [uninstall script](https://github.com/pfsense/FreeBSD-ports/blob/devel/security/pfSense-pkg-snort/files/usr/local/pkg/snort/snort_uninstall.php) deletes when the flag is missing.
- **The trap.** FreeRADIUS warns that with keeping off, settings are wiped on "uninstall/reinstall/upgrade". `pkg` runs the old package's remove script [during an upgrade](https://github.com/freebsd/pkg/blob/main/libpkg/pkg_add.c), so the hook that deletes the settings runs at updates too [from source]. On the clone path the hooks probably don't run (analysis).
- Even with keeping off, empty remnants can stay in the configuration ([thread](https://forum.netgate.com/topic/173065/wireguare-leftovers-after-removal)) [from users].

### Backup and restore

- A backup holds registrations and settings, never programs ([options](https://docs.netgate.com/pfsense/en/latest/backup/configuration.html)). "Some packages require extra backup methods for their data" ([caveats](https://docs.netgate.com/pfsense/en/latest/backup/caveats.html)) [from docs].
- After a full restore and a restart, [`rc.package_reinstall_all`](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/rc.package_reinstall_all) installs each listed package in the background and deletes installed ones that aren't listed. The package pages are locked meanwhile [from source].
- **It gives up.** After five failed rounds it clears its marker with "ABORTED due to lack of internet connectivity", and nothing tries again [from source].
- **It can claim success wrongly.** Only a failed refresh of the repository counts as a failure; the result of each package's install is ignored ([L1146-1242](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/inc/pkg-utils.inc#L1146-L1242)) [from source].
- **A package gone from the repository.** The first attempt to remove its registration fails on a bug ([L1223](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/inc/pkg-utils.inc#L1223)), but [`rc.start_packages`](https://github.com/pfsense/pfsense/blob/9363ac5b/src/etc/rc.start_packages#L66), run right after, drops it. The package's own settings stay [from source].
- A real failure: a restore onto 2.7.0 read 2.7.2's repository, the PHP check refused the installs, and WireGuard was gone until the system was upgraded ([thread](https://forum.netgate.com/topic/189791/pfsense-won-t-load-packages-after-restore)) [from users].

### Web UI

- [`head.inc`](https://github.com/pfsense/pfsense/blob/9363ac5b/src/usr/local/www/head.inc#L143-L193) adds a package's menus from their copies in the configuration, filtered by the user's rights [from source]. Copies go stale: duplicates after a reinstall, fixed in [2.8.0](https://docs.netgate.com/pfsense/en/latest/releases/2-8-0.html) (#15700), and old menus after a restore, fixed in [26.10](https://docs.netgate.com/pfsense/en/latest/releases/26-10.html) (#16913) [from docs].
- Simple packages describe their form in XML, as [Tailscale](https://github.com/pfsense/FreeBSD-ports/blob/devel/security/pfSense-pkg-Tailscale/files/usr/local/pkg/tailscale.xml) does. Large ones bring their own PHP pages, as [pfBlockerNG](https://github.com/pfsense/FreeBSD-ports/blob/devel/net/pfSense-pkg-pfBlockerNG/files/usr/local/pkg/pfblockerng.xml) does [from source].

### Third parties

- The official way in is a pull request to Netgate's ports. Being in the repository doesn't mean supported: for pfBlockerNG, Snort and Suricata, Netgate's support helps only with installing ([list](https://www.netgate.com/supported-pfsense-plus-packages)) [from docs].
- Other repositories are **unsupported and strongly warned against, but not blocked**. The docs name a "significant risk of breaking the installation" and possibly "unbootable systems", even after they are removed ([packages](https://docs.netgate.com/pfsense/en/latest/packages/index.html)) [from docs].
- Authors go around it:
  - The REST API package is added with `pkg-static add` from GitHub, one build per pfSense version, and must be installed again after every upgrade, because the upgrade removes it ([guide](https://github.com/pfrest/pfSense-pkg-RESTAPI/blob/master/docs/INSTALL_AND_CONFIG.md)) [from docs].
  - pfBlockerNG runs a signed repository of its own, ranked above Netgate's, so the web UI's buttons fetch its builds ([repository](https://pkg.pfblockerng.com), [README](https://github.com/pfBlockerNG/pfBlockerNG)) [from docs].

### What is changing

- 26.10 merges CE and Plus and splits the OS into small packages, so that fixes can ship between releases ([notes](https://docs.netgate.com/pfsense/en/latest/releases/26-10.html)). Its date was still open when this was read ([versions](https://docs.netgate.com/pfsense/en/latest/releases/versions.html)) [from docs].
- **The PHP web UI that packages plug into will be retired**, with notice ([pfSense at 20](https://www.netgate.com/blog/pfsense-at-20)) [from docs]. The REST API package's author expects packages like it to stop working then, and says there is no public documentation for moving them ([announcement](https://github.com/pfrest/pfSense-pkg-RESTAPI/discussions/962)) [from users]. Packages that plug into the system's own code end when that code does (analysis).

### What users complain about

Our own grouping of the threads found, not a count. All [from users].

1. **A package update breaks the box while a system update waits.** Updating ACME on 23.05.1 brought a newer PHP that couldn't find its `libcrypto`, and updates stopped working ([thread](https://forum.netgate.com/topic/199446/upgraded-a-package-and-broke-updates.-how-to-fix/7)).
2. **An empty package list**, on 2.7.0 above all ([thread](https://forum.netgate.com/topic/184342/package-manager-wont-load-available-packages/4)).
3. **Packages missing after an upgrade or a restore** ([thread](https://forum.netgate.com/topic/140215/recover-config-xml-does-not-trigger-reinstallation-of-packages)).
4. **Slow updates, and nobody clearly responsible.** Zabbix 7.0 was missing five months after its release ([thread](https://forum.netgate.com/topic/194264/feedback-on-challenges-with-the-pfsense-package-development-process)).
5. **Fear of losing a package.** Squid had been deprecated for years and was still listed in 2.8 ([thread](https://forum.netgate.com/topic/198093/pfsense-and-squid-going-forward/3)).
6. **Packages that patch the system.** An older API package replaced a system file, and the dashboard crashed after the 2.6 upgrade ([thread](https://forum.netgate.com/topic/170025/crash-report-after-upgrading-to-2-6-yesterday/21)).

## OPNsense

### Package and signing

- A plugin is a `Makefile`, a description and a `src/` tree that maps onto `/usr/local`. The smallest `Makefile` is five variables and an include ([helloworld](https://github.com/opnsense/plugins/blob/deb9d4f040d5ee95e36a19c1c679d9791a13e4b8/devel/helloworld/Makefile)) [from source].
- **Install scripts are mostly generated** from what the plugin ships: models get migrations, templates are rendered, caches are flushed ([plugins.mk](https://github.com/opnsense/plugins/blob/deb9d4f040d5ee95e36a19c1c679d9791a13e4b8/Mk/plugins.mk#L156-L240)). No script to run before removal is generated, so stopping a service cleanly is the author's job [from source].
- Each plugin installs a JSON file with its id, version, tier and conflicts ([template](https://github.com/opnsense/plugins/blob/deb9d4f040d5ee95e36a19c1c679d9791a13e4b8/Templates/version)) [from source].
- Plugins are built by the project from the release's branch ([plugins.sh](https://github.com/opnsense/tools/blob/277bffad9913d6cc522c5c6ef7521aeefc4fee30/build/plugins.sh)). The index is signed. Each package also gets a `.sig` file ([common.sh](https://github.com/opnsense/tools/blob/277bffad9913d6cc522c5c6ef7521aeefc4fee30/build/common.sh#L1270-L1298)), but those sit beside what the code calls bootstrap links, so don't assume an ordinary install checks them [from source].
- The box trusts keys by fingerprint: [one trusted and 22 revoked](https://github.com/opnsense/core/tree/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/etc/pkg/fingerprints/OPNsense), so keys are changed regularly. Mirrors need no trust, and [some are plain HTTP](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/mvc/app/models/OPNsense/Core/repositories/opnsense.xml) [from source].

**Tiers** ([support.rst](https://github.com/opnsense/docs/blob/585979b2107f1b54b92dbc5f19854f8624bdc62d/source/support.rst)) [from docs]:

| Tier | Meaning |
| --- | --- |
| 1 | The core team's; a failure blocks a release |
| 2 | The core team's; known issues may ship |
| 3 | The community's; removed when its maintainer stops and nobody takes over |
| 4 | Development builds, no tier set, or any third-party repository |

- The default is 3; 12 plugins set 2 and none sets 1 ([plugins.mk](https://github.com/opnsense/plugins/blob/deb9d4f040d5ee95e36a19c1c679d9791a13e4b8/Mk/plugins.mk#L49)) [from source].
- **The tier isn't a stable sign of trust.** Whatever the `OPNsense` or `SunnyValley` repository doesn't offer *right now* is shown as tier 4, so an official plugin is too when the repository can't be reached ([FirmwareController.php](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/mvc/app/controllers/OPNsense/Core/Api/FirmwareController.php#L810-L917)) [from source].

### Find, install, update, remove

- Tiers 1 and 2, and anything installed or configured, show by default. A link shows the community's ([firmware.volt](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/mvc/app/views/OPNsense/Core/firmware.volt#L445-L489)) [from source].
- **Install** is refused when the system is older than the repository ("Installation out of date") ([install.sh](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/scripts/firmware/install.sh#L34-L48)) [from source].
- **Update** has no way of its own; plugins move with the system ([update.sh](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/scripts/firmware/update.sh)) [from source].
- **Remove** asks once, then removes the package and the dependencies nothing else needs ([remove.sh](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/scripts/firmware/remove.sh)) [from source].

### The list of wanted plugins

[`register.php`](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/scripts/firmware/register.php#L135-L203) keeps a list of plugins in the configuration. The page compares it with the disk and the repository ([firmware.volt](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/mvc/app/views/OPNsense/Core/firmware.volt#L419-L444)) [from source]:

| Installed | Listed | Offered | Label |
| --- | --- | --- | --- |
| yes | yes | yes | installed |
| yes | yes | no | orphaned |
| yes | no | any | misconfigured |
| no | yes | any | missing |

- "Resolve plugin conflicts" then offers to look at the list, to install what is missing, or to rewrite the list to match the disk ([firmware.volt](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/mvc/app/views/OPNsense/Core/firmware.volt#L942-L949)) [from source].
- Installing what is missing is refused while the system is out of date ([sync.subr.sh](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/scripts/firmware/sync.subr.sh)). It runs by itself after minor updates started from the console or cron ([rc.firmware.subr](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/etc/rc.firmware.subr)), but not after those started in the web UI, nor after a major upgrade [from source].
- The list was asked for in 2017. A developer chose it over mapping sections of the configuration to plugins, and noted that every plugin looks orphaned when the mirror is out of date ([core#1663](https://github.com/opnsense/core/issues/1663)) [from users].

### System upgrades

- **Minor:** an ordinary package upgrade. When it fails it stops and asks the owner to start it again; no way back was seen in the scripts [from source].
- **Major:** a complete package set is fetched, then installed offline after a restart. Every package lock is removed and packages are forced to the new set ([opnsense-update](https://github.com/opnsense/update/blob/c84dbe08befd3e905255ed709113085bb7bf01b9/src/update/opnsense-update.sh.in#L1157-L1207)) [from source]. No web or SSH server runs meanwhile ([updates.rst](https://github.com/opnsense/docs/blob/585979b2107f1b54b92dbc5f19854f8624bdc62d/source/manual/updates.rst)) [from docs].
- **The check beforehand** covers the core package and `pkg` only, not plugins or other repositories ([10-sanity.sh](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/etc/rc.syshook.d/upgrade/10-sanity.sh)) [from source].
- **Features moved out of the core** are handled in two ways. 25.7 installed `os-isc-dhcp` by itself ([hook](https://github.com/opnsense/core/blob/stable/25.7/src/etc/rc.syshook.d/upgrade/20-isc-dhcp-plugin.sh)) [from source]. In 26.7 the old firewall pages became `os-firewall-legacy`, to be installed by hand, though the rules go on working ([changelog](https://github.com/opnsense/changelog/blob/beba5f96a98a4fb94fa1fb8a49dc3fce63a24270/community/26.7/26.7#L98)) [from docs].
- **Dropped plugins.** The text "End of life: please use os-ndp-proxy-go" and the mark that stops the build came in [one commit](https://github.com/opnsense/plugins/commit/b495e6b0) [from source], so no package with that text was published (analysis). Owners get a [changelog line](https://github.com/opnsense/changelog/blob/beba5f96a98a4fb94fa1fb8a49dc3fce63a24270/community/26.7/26.7#L82) and the label "orphaned". Nothing in the plugin list names the successor.
- **Orphans** aren't removed on purpose anywhere in the code read. AdGuard Home, from a third-party repository, went through 26.7 as "orphaned" and kept working, after its repository was turned off first ([forum](https://forum.opnsense.org/index.php?topic=52384.0)) [from users].

### What removal leaves

- **Settings** stay in the configuration, and return with a reinstall ([forum](https://forum.opnsense.org/index.php?topic=25085.0)) [from users].
- **Generated files** stay, since `pkg` doesn't know them. Only four plugins ship a remove script of their own, [CrowdSec](https://github.com/opnsense/plugins/blob/deb9d4f040d5ee95e36a19c1c679d9791a13e4b8/security/crowdsec/%2BPOST_DEINSTALL.post) among them [from source].
- **References** stay. After HAProxy was removed its certificate couldn't be deleted, as the leftover settings still used it. A developer called it a catch-22, since clearing the settings needed the plugin ([core#8573](https://github.com/opnsense/core/issues/8573#issuecomment-2823885050)) [from users].
- **The cure** came in 26.1: a page that lists every section, marks some "(not installed)" and clears them ([ConfigMaintenance.php](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/mvc/app/library/OPNsense/Core/ConfigMaintenance.php#L88-L135)). The dialog for removing a plugin doesn't mention it [from source].

### Backup and restore

- A backup holds the settings and the list, not the packages, and [the restore page](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/www/diag_backup.php#L295-L350) only replaces the configuration [from source]. The lead developer names the resolver as the way to get plugins back ([forum](https://forum.opnsense.org/index.php?topic=24303.0)) [from users].
- **The trap:** the resolver refuses while the system is out of date, and a fresh install usually is. So the order is restore, update, resolve (analysis). The backup documentation doesn't mention plugins ([backups.rst](https://github.com/opnsense/docs/blob/585979b2107f1b54b92dbc5f19854f8624bdc62d/source/manual/backups.rst)) [from docs].

### Web UI

- There is no registration. The core scans folders for [menus](https://github.com/opnsense/core/blob/62794525a6f99b3fcd65796ec5a5ccd6c37f5557/src/opnsense/mvc/app/models/OPNsense/Base/Menu/MenuSystem.php#L115-L155), [permissions](https://github.com/opnsense/plugins/blob/deb9d4f040d5ee95e36a19c1c679d9791a13e4b8/devel/helloworld/src/opnsense/mvc/app/models/OPNsense/HelloWorld/ACL/ACL.xml), [models](https://github.com/opnsense/plugins/blob/deb9d4f040d5ee95e36a19c1c679d9791a13e4b8/devel/helloworld/src/opnsense/mvc/app/models/OPNsense/HelloWorld/HelloWorld.xml) and [forms](https://github.com/opnsense/plugins/blob/deb9d4f040d5ee95e36a19c1c679d9791a13e4b8/devel/helloworld/src/opnsense/mvc/app/controllers/OPNsense/HelloWorld/forms/general.xml). A broken menu file is logged and skipped [from source].
- A plugin's PHP runs in the web UI's process and its package scripts as root, so nothing is isolated (analysis).

### Third parties

- **An approved vendor.** `os-sunnyvalley` is an official plugin whose only job is to add Zenarmor's repository and its fingerprint ([source](https://github.com/opnsense/plugins/tree/deb9d4f040d5ee95e36a19c1c679d9791a13e4b8/vendor/sunnyvalley)) [from source].
- **A community repository.** The owner fetches a file as root, and its plugins then appear at tier 4 ([README](https://github.com/mimugmail/opn-repo)) [from docs]. [That file](https://www.routerperformance.net/mimugmail.conf) sets no signature type, and `pkg`'s default is to check none ([pkg.conf](https://github.com/freebsd/pkg/blob/main/docs/pkg.conf.5)) [from docs]. No warning was found at the moment a repository is added [unverified].
- The 26.7 notes say third-party repositories "may interfere", and advise removing them or waiting ([changelog](https://github.com/opnsense/changelog/blob/beba5f96a98a4fb94fa1fb8a49dc3fce63a24270/community/26.7/26.7#L100)) [from docs].

### What users complain about

All [from users].

1. **A restore doesn't bring plugins back**, and the docs don't say so ([core#3297](https://github.com/opnsense/core/issues/3297), [forum](https://forum.opnsense.org/index.php?topic=30201.0)).
2. **The resolver is hard to find.** One user found it only after editing the XML by hand ([forum](https://forum.opnsense.org/index.php?topic=35186.0)).
3. **Third-party repositories block upgrades.** 26.7 failed until one was removed ([opn-repo#300](https://github.com/mimugmail/opn-repo/issues/300)), and Zenarmor couldn't be installed again after it ([forum](https://forum.opnsense.org/index.php?topic=52382.0)).
4. **"Orphaned" misleads.** One user saw it on many official plugins; the developer blamed a `pkg` from FreeBSD's repository ([forum](https://forum.opnsense.org/index.php?topic=51702.0)).
5. **Slow security updates**, and no one to ask ([forum](https://forum.opnsense.org/index.php?topic=53227.0)).
6. **Features that vanish into plugins.** After importing an old backup a user couldn't edit the firewall rules, and didn't know the plugin's name ([forum](https://forum.opnsense.org/index.php?topic=53117.0)).

## Home Assistant OS

- **Package.** An app (formerly add-on) is a container image and a [`config.yaml`](https://github.com/home-assistant/developers.home-assistant/blob/master/docs/apps/configuration.md) that names its version, options, their schema and the rights it wants [from docs].
- **Find.** The store groups apps by [repository](https://github.com/home-assistant/developers.home-assistant/blob/master/docs/apps/repository.md), each a Git repository. Four come built in, and the owner can add others by their address; the [docs](https://github.com/home-assistant/home-assistant.io/blob/current/source/common-tasks/os/apps.markdown) warn that nobody vouches for those [from docs].
- **Settings.** The core draws and checks the options. An app's own web page is reached through a proxy that handles the login ([ingress](https://github.com/home-assistant/developers.home-assistant/blob/master/docs/apps/presentation.md#ingress)) [from docs].
- **Update by itself** ([`_update_apps()`](https://github.com/home-assistant/supervisor/blob/7d0abca44f2ea8404a4be2c513c07f13689ae03c/supervisor/misc/tasks.py#L109)) [from source]: off unless chosen; waits until a version is a day old; won't cross one listed in `breaking_versions`; skips when the saved options fail the new schema; asks for a backup first.
- **No automatic way back.** An update fetches the new image, stops the app, removes the old image and only then starts the new one ([`App.update()`](https://github.com/home-assistant/supervisor/blob/7d0abca44f2ea8404a4be2c513c07f13689ae03c/supervisor/apps/app.py#L1349)) [from source]. The way back is that app's backup. 2025.1 took away the choice to make one before an update, and 2025.2 [brought it back](https://github.com/home-assistant/home-assistant.io/blob/current/source/_posts/2025-02-05-release-20252.markdown) after "a lot of feedback" [from docs].
- **Remove.** The app's private data always goes, credentials included. A choice decides about its configuration folder. To keep data, the docs say to make a backup first ([Uninstalling an app](https://github.com/home-assistant/home-assistant.io/blob/current/source/common-tasks/os/apps.markdown)) [from docs].
- **Backup.** It holds options, data and the version. A prebuilt image isn't in it and is fetched again; one built on the device is ([app.py](https://github.com/home-assistant/supervisor/blob/7d0abca44f2ea8404a4be2c513c07f13689ae03c/supervisor/apps/app.py#L1925)) [from source].
- **Signatures** were [turned off](https://github.com/home-assistant/supervisor/pull/4217) in 2023 and [removed](https://github.com/home-assistant/supervisor/pull/6236) in 2025. The notes say the check covered the download but not the image on disk, and point to dm-verity [from source].
- **System upgrade.** Apps are separate from the OS and aren't rebuilt with it. A manifest can require a lowest version of Home Assistant [from docs].
- **Complaint.** "There is nothing in the UI to control this", from a user who wanted the version before a breaking update ([thread](https://community.home-assistant.io/t/how-do-i-roll-back-an-addon-to-a-previous-version/821881)) [from users].

## Flatcar

**Official extensions** follow the OS version:

- **Install.** One name per line in `/etc/flatcar/enabled-sysext.conf` ([docs](https://github.com/flatcar/flatcar-website/blob/main/content/docs/latest/sys-ext/_index.md)) [from docs].
- **OS upgrade.** Every enabled extension is fetched for the new version and checked with the OS's update key, and the running version's copy is kept. If one can't be fetched, the OS upgrade fails ([flatcar-postinst](https://github.com/flatcar/update_engine/blob/main/flatcar-postinst#L189-L240)) [from source].
- **Boot.** The file that matches the booted version is linked, so going back needs no extra logic ([initrd](https://github.com/flatcar/bootengine/blob/HEAD/dracut/99setup-root/initrd-setup-root-after-ignition#L145-L170)) [from source].
- **The trap.** When that file is missing it is fetched at boot, and a failure prints "Failing boot" and stops. A failed *merge* only prints "continuing boot" (same file) [from source].

**The bakery** is a separate collection, independent of the OS:

- Its images are self-contained and match any system ([generate.sh](https://github.com/flatcar/sysext-bakery/blob/main/lib/generate.sh#L154)), which is closer to our plugins than the official ones are. Three versions are kept ([docs](https://github.com/flatcar/sysext-bakery/blob/main/docs/index.md)) [from source, from docs].
- Its published template sets [`Verify=false`](https://github.com/flatcar/sysext-bakery/blob/main/lib/sysupdate.conf.tmpl) [from source]. A [pull request](https://github.com/flatcar/sysext-bakery/pull/175) for signed images, from August 2025, was still open.

**Complaints** [from users]:

- One bad configuration "brings all overlays down", and a refresh takes them away for a moment ([#1328](https://github.com/flatcar/Flatcar/issues/1328)).
- Others can't safely ship extensions tied to the OS version, as a machine doesn't check that a matching one exists before it upgrades ([#2426](https://github.com/flatcar/Flatcar/issues/2426)).
- The three kinds of extension confuse ([#1476](https://github.com/flatcar/Flatcar/issues/1476)).

## systemd 257 and Debian 13

Why the proposal doesn't use system extensions, as far as the sources bear on ADR 0017:

- **One bad image stops them all.** An image that fails its policy, its verity check or its mount ends the loop with an error, and no extension is merged. Only a version that doesn't match is skipped quietly ([sysext.c](https://github.com/systemd/systemd/blob/v257/src/sysext/sysext.c), `merge_subprocess()`) [from source].
- **Refreshing leaves a gap** with neither the old nor the new files, and extensions give "no security isolation" ([manual](https://github.com/systemd/systemd/blob/v257/man/systemd-sysext.xml)) [from docs].
- **Signed only isn't one setting.** The default accepts unsigned images, and a policy that doesn't still lets a plain folder in without any check (`sysext.c`, as above) [from source].
- **Matching versions would need work.** `SYSEXT_LEVEL` is compared only when both sides set it; otherwise `VERSION_ID` decides ([extension-util.c](https://github.com/systemd/systemd/blob/v257/src/shared/extension-util.c)) [from source], and Debian's is the same for a whole release (analysis).
- **The update tool is half there.** Debian 13 has `systemd-sysupdate` but not `updatectl` or its daemon ([files](https://packages.debian.org/trixie/amd64/systemd-container/filelist)) [from source], and upstream plans to drop the D-Bus interface ([NEWS](https://github.com/systemd/systemd/blob/main/NEWS)) [from docs].
- **Against us:** portable services, the nearest thing to ADR 0017 that systemd offers, "aren't supposed to manage anything in their own environment (such as the network)" ([docs](https://github.com/systemd/systemd/blob/v257/docs/PORTABLE_SERVICES.md)) [from docs].

## Smaller appliances, in passing

- **TrueNAS** takes a snapshot of an app's data [before an upgrade](https://github.com/truenas/middleware/blob/master/src/middlewared/middlewared/plugins/apps/upgrade.py) and can [go back](https://github.com/truenas/middleware/blob/master/src/middlewared/middlewared/plugins/apps/rollback.py) with settings and data. The owner starts it; a version that won't start isn't undone by itself. Neither works while the app is stopped [from source]. Authors ship [migrations](https://github.com/truenas/apps/blob/master/CONTRIBUTIONS.md#updates-and-migrations) of saved settings [from docs]. Its costliest moment was changing what apps run on: users found [all their apps gone](https://forums.truenas.com/t/updating-to-25-04-caused-apps-to-disappear/56591) [from users].
- **Synology** [removed package signing](https://help.synology.com/developer-guide/breaking_changes.html) in DSM 7, without giving a reason, and made every package run as its own user. A package's `etc`, `var` and `home` [survive removal](https://help.synology.com/developer-guide/integrate_dsm/fhs.html) [from docs].
- **OpenWrt** keeps settings but not packages at an upgrade; with `-k` it saves a [list of names](https://github.com/openwrt/openwrt/blob/main/package/base-files/files/sbin/sysupgrade) [from source]. A server can [build an image](https://github.com/openwrt/asu/blob/main/README.md) that includes them [from docs], and was [overloaded](https://forum.openwrt.org/t/attended-sysupgrade-preserving-packages/248296) after a release [from users]. In its web UI, a right given to one app is open to "any code running from the web UI" ([LuCI example](https://github.com/openwrt/luci/blob/master/applications/luci-app-example/README.md)) [from docs].

## Not answered here

- How any of this behaves on a running box. Nothing was run.
- pfSense's current releases beyond what their notes say: their source isn't in the public branches read.
- How large each complaint is. The threads show that a problem exists, not how many have it.
