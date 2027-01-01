# Plugins

What a plugin is, how an owner gets one, and how it runs. First settled by [Grilling: the plugin architecture](https://github.com/aquamoth/wrenway/issues/31); [Grilling: the first version of the plugin host](https://github.com/aquamoth/wrenway/issues/375) settled this version, which [#368](https://github.com/aquamoth/wrenway/issues/368) built. Why a plugin runs the way it does is in [ADR 0017](../adr/0017-a-plugin-runs-in-a-root-folder-of-its-own.md). What others do, and what it taught, is in the research on [#374](https://github.com/aquamoth/wrenway/issues/374). Vocabulary is in [`CONTEXT.md`](../../CONTEXT.md).

## Principles

- **Every VPN is a plugin** (the owner's decision). So is any other feature that brings third-party software, talks to services outside the box, or that only some households want, when that pays off.
- **What the daily view and first boot need stays in the core:** accounts, devices and access groups (Untrusted, Visitors and the black hole included), reachability, pauses, schedules and overrides, the Wi-Fi code, the WAN, revisions, the confirm window and the lockout rules, and the MCP server.
- **A plugin fails alone.** Whatever a plugin does, the household's internet, firewall and web UI go on.
- **The router carries nothing for plugins nobody installed** but the host itself.
- **The plugin host grows with real plugins.** It offers only what some plugin needs.
- **A box too small for plugins takes none** ([#373](https://github.com/aquamoth/wrenway/issues/373)): its HAL says so in the handshake (`plugins`), and the Settings tab has no Plugins row there. It is so on a home router's own hardware, under OpenWrt: little memory and flash, no systemd to run a plugin, and a processor no plugin is built for.

## The owner's view

**Plugins**, on the Settings tab, opens the list: the installed ones first, then the ones on offer. While there are none it says why: "The list couldn't be fetched", "The list couldn't be used" (what came isn't an index the router takes), "Needs a newer Wrenway" (it is of a later format) or "No plugins on offer.". A plugin's sheet has one main button.

| State | The value shown | Button |
| --- | --- | --- |
| On offer | | **Install** |
| On offer, without the memory or the disk for it | "Needs 40 MB more memory." or "Needs 20 MB more disk." | **Install**, ruled out |
| Installed, and it no longer fits in the memory (after a restore) | "Needs 40 MB more memory." | |
| Installed, and made for other hardware (after a restore) | "Not for this router", red | |
| Installing or updating | the percent | |
| Running | what the plugin says of itself, such as "Connected" | |
| Something to do | what the plugin asks for, such as "Waiting for you to sign in" | its link, such as **Sign in · example.com** |
| A newer version | | **Update to 1.2.0**, a text button beside such a link |
| Installed, but its files aren't here (after a restore) | "Waiting to be fetched" | |
| The same, while Wrenway itself is on trial | "Waiting for Wrenway's trial to end" | |
| It keeps failing | "Not working", red | |
| No version fits this Wrenway | "Needs a newer Wrenway" | |
| Its file was refused | "The file couldn't be used", red | **Try again** |
| Under 64 MiB left on the disk, or no room for the plugin | "The disk is full", red | |
| An update didn't work | "1.2.0 didn't work. 1.1.0 runs." | |
| An update never ran | "1.2.0 couldn't be fetched. 1.1.0 runs.", "There was no room for 1.2.0. 1.1.0 runs." or "1.2.0 couldn't be used. 1.1.0 runs." | **Update to 1.2.0** |
| The version it runs was withdrawn | "1.1.0 was withdrawn" | **Update to 1.2.0**, once there is one |
| No longer on offer | "No longer updated", and its successor if it has one | |

Under that are the steps that set it up, for a plugin that has any (below), then its settings, and **Remove**, confirmed by "Its data is erased." (its settings stay in History).

Only the root account installs, updates and removes, once the router is activated and runs from its own disk. Any owner changes a plugin's settings.

## Rules

- **The configuration says which plugins there are, and their settings.** Installing, removing and changing a setting are changes like any other: in History, in a rollback, in the configuration file. So a restored router fetches its plugins again by itself, one by one, and keeps trying until it has them.
- **The version is not in the configuration,** as Wrenway's own isn't. A rollback never changes a plugin's version.
- **The newest version that fits is installed,** but for one whose trial failed on this router, while there is another: so a restored router doesn't fetch what didn't work. Updates are the owner's, by the button, or come by themselves at night ([#399](https://github.com/aquamoth/wrenway/issues/399), ["Releases and automatic updates"](upgrades.md#releases-and-automatic-updates)): one at a time, each tried once a night.
- **The router offers only what it can run** ([#404](https://github.com/aquamoth/wrenway/issues/404); "What a plugin needs", below). A plugin for another processor or other hardware isn't listed. One there is no memory or disk for is, with how much it lacks: removing another makes room.
- **An update is on trial for a minute.** If the plugin doesn't start, stops, or doesn't answer in that time, the version before is started again, and the update is offered again only when there is a newer one. A version that never ran, since it couldn't be fetched, its file was damaged on the way or the box couldn't run it in five minutes, hasn't failed: the update ends, the version before runs, and the update stays on offer for the owner to try again. The version on trial is remembered nowhere: a restart in that minute returns to the version before.
- **A plugin the configuration doesn't name is stopped, and nothing of it is erased.** So a rollback past its installation, or a window that reverts, costs nothing: when it is back, it runs at once.
- **A plugin's own data** (such as the identity it signed in with) is erased by **Remove** and by a factory reset alone. Remove erases once no confirm window is open, so a Remove that is reverted loses nothing, and a plugin installed again before that has its data still. A configuration file with everything holds it ([#400](https://github.com/aquamoth/wrenway/issues/400)), and a router restored from one goes on as the plugin that was saved, signed in; after a restore of the settings alone, the owner signs in again. An install from a live router that restored such a file carries it on. It may be from a newer version of the plugin than the one the router fetches, which the plugin has to cope with, as after an update that failed. A router that isn't activated yet has no owner, so it erases every plugin it finds: one that a factory reset couldn't erase, or that of an older Wrenway didn't know of.
- **A version leaves its data readable to the versions before it,** since a trial, or Wrenway going back, may return to one. Each plugin's tests run the new version, then the old, on the same data.
- **Nothing about plugins changes while Wrenway itself is on trial:** none is fetched, updated or erased.
- **Without internet** installed plugins run on; only the list, and the files of a plugin that has none here, wait.
- **The router asks for the list** when the owner opens Plugins, once a day while any plugin is installed, and at night when it updates itself. A router without plugins never asks on its own.

## The plugin file

`<id>-<version>-<platform>.wrenway-plugin`, for `x86-64` or `arm64`: a tar archive compressed with Zstandard, of

1. `manifest.json`: the format (1), the plugin's id, name, one-line summary, version, platform, the version of the plugin interface it speaks, what it needs of the router (below), its settings (below), and every file: its path, size, SHA-256 and whether it is a program;
2. `manifest.sig`: an Ed25519 signature of `wrenway-plugin-v1`, a newline and the manifest's bytes;
3. `signers.md`: the signers file its build carried, as in an upgrade file;
4. the files, in the manifest's order. One is the program `plugin`.

**The plugin index** is `index.tar`: `index.json`, `index.sig` (the same, over `wrenway-plugin-index-v1`, a newline and the index) and `signers.md`. It lists each plugin's name, summary, versions (platform, interface, needs, file, size, SHA-256), the files of versions withdrawn, whose names are never used again, and, for one no longer made, its successor, and has a serial number: a router refuses an index older than the newest it has seen.

Both are assets of one permanent release in the project's repository, tagged `plugins`, and so are the plugin files. The release keys sign them ([ADR 0014](../adr/0014-upgrades-are-signed-files-tried-once-by-the-platforms-own-boot.md)); a development image takes the development key too. The router checks a plugin's own signature, so where a file came from doesn't matter. Nothing signed expires, as with upgrades: a router that has seen no newer index takes an old one.

An id is 2 to 24 of `a-z`, `0-9` and `-`, starting with a letter (it names a user, and systemd's names end at 31). A version is three numbers with an optional pre-release. A file's path is relative, of plain names, and none of the folders systemd makes at the root (`dev`, `etc`, `proc`, `root`, `run`, `sys`, `tmp`, `usr`, `var`).

## What a plugin needs

```json
"needs": { "memory": { "usual_mib": 64, "most_mib": 256 }, "hardware": ["raspberry-pi"] }
```

- **Memory:** what it takes in ordinary use, which the router sets aside for it, and the most it may use, which the HAL holds it to. A plugin of interface 1 can't say, and counts for 256 MiB of both. A declared number can be wrong: so it is measured before a plugin is published ([`development/plugins.md`](../development/plugins.md#what-it-needs)), and the limit protects the router.
- **The memory for all plugins** is what the router has less 640 MiB, for Wrenway and the household's connections: Wrenway used 423 on a Raspberry Pi with three devices. The HAL works it out, tells the core, and holds all plugins together to it. Each installed plugin takes its ordinary use of it, or its update's while that is more.
- **One that doesn't fit isn't installed, and an update that doesn't isn't made:** both are ruled out, with how much is lacking, and the version before runs on.
- **An installed one may no longer fit,** as when a configuration is restored on a smaller router. It stays in the configuration, is neither fetched nor run, says what it lacks, and runs by itself once there is memory. Those that run come first, then those whose files are here, then the rest, by id. The owner sets no order, and no memory.
- **Hardware:** the boxes it is for, any one of them, by names the HAL gives its own box. There is one name, `raspberry-pi`; each is a family of boxes, and is added to the HAL with the first plugin that asks for it. Without any it is for every box. What a plugin may read of the hardware is settled with the first that needs it.
- **A need the router doesn't know isn't met:** the version counts as one for a newer Wrenway.
- **The disk** isn't declared: the index has the size of the file and of what it unpacks to.

## How it runs

```
 owner ── REST ── core ── Varlink ── HAL ── systemd ── wrenway-plugin@tailscale.service
                   │                                          │ (its own user and root folder)
                   └───────────── Varlink, Plugin1 ───────────┘
```

1. **The core** decides. It reads the index, downloads a file into its cache directory, and hands the HAL the plugins area: which plugins run, at which version, the file of a version the HAL doesn't have, and which plugins' data to erase. Each hand-over has a number, which the HAL's reports carry, and a plugin that was refused is tried again when the area comes with a new one.
2. **The HAL** unpacks a version, checks every file of it against the signed manifest each time before it runs, starts, stops and erases, and trusts nothing of the core's: the signature is its own to check. A version that turns out damaged never takes down the one that runs. How the Debian HAL does it is in [`hal.md`](hal.md#plugins).
3. **systemd** runs each as a service from a template in the image: the plugin's folder as its root, a user of its own (`plugin-<id>`), one directory it may write, no capabilities, at most the memory its manifest says. Of the image it sees the resolver's address and the certificate authorities, nothing else. When it stops it is started again, and never given up. systemd holds its socket meanwhile, so a call waits rather than fails.
4. **The core talks to the plugin** over that socket, `org.wrenway.Plugin1`, on one connection it keeps until the settings change or it breaks, each call limited to 10 seconds and each answer to 64 KiB:
   - `GetInfo`: its id and version, first on every new connection. Another version than the core expects, started in its place meanwhile, isn't sent this one's settings;
   - `Configure`: the settings, once that is answered. What the core wrote to a plugin that hangs or is starting stays in its socket and is read in no order, so settings sent there could win over newer ones;
   - `Status`: whether it is well, what to show, a link if the owner has something to do, and the steps that set it up.

   What it says is shown to a signed-in owner, so the core takes lines of at most 100 characters, without control characters, at most 20 steps, each with at most 5 lines on how, and only `https` links, whose host the page shows.

**What is true where.** The configuration says which plugins are wanted. The store on the disk says what is there. The core's own table is only a preference (the last version that passed its trial here), a version not to offer again, and what Remove still has to erase. One loop in the core compares the three at every change, and starts again from them after any restart, so there is no state it can't leave.

**No plugin holds up the router.** The area is handed last and answered at once; the work goes on beside, and what comes of it is an observation. A plugin that fails, hangs or floods is its own trouble:

- **The disk:** 5% of `/var` is kept for the core and root (`tune2fs -m 5 -g wrenway-hal`), since a core that can't open its store restarts the router. Under 64 MiB free, plugins are stopped. ext4 keeps no inodes that way, so the HAL tells the core there is no room at all once fewer than 5% of them are left. It looks every 2 seconds, and a plugin that does nothing but make empty files can take the last ones before it is stopped; closing that takes a quota for each plugin (below). A download starts only when the file and what it unpacks to fit.
- **The memory:** each plugin is held to the most it says it may use, and all together to what the router has for them (above). The Raspberry Pi's firmware turns the kernel's memory limits off; its image turns them on again.
- **The connections:** all plugins together have at most 4096 open through the firewall, so none fills the table that the whole home's connections are in. A rule of the firewall's own drops the rest.
- **The log:** they write to a journal of their own, of 8 MiB, so none pushes out the router's.
- **The router's own services:** a plugin can't take the ports of RADIUS, mDNS, SSDP or the resolver (`SocketBindDeny=`), and all plugins together have at most 256 connections open to the router itself (below).

**What this guards against is a plugin that goes wrong, not one that means harm** (the owner's decision). A plugin is signed with the release key, as the router's own programs are, and a hostile one on the home's network is as bad as any hostile device there. So a plugin may reach the router as a device at home may: its web UI, behind the admin password, and its resolver. That is what lets the owner manage the home from afar: tailscaled hands what comes to the router's address in the owner's network on to `127.0.0.1`, and the router has an address in every chosen subnet. What is limited is how much a plugin may use:

```
chain output {
	type filter hook output priority filter; policy accept;
	meta skgid wrenway-plugins ct state new ct count over 4096 drop
	meta skgid wrenway-plugins fib daddr type local meta l4proto tcp ct state new ct count over 256 drop
}
```

- **256 connections to the router itself,** since the core may have 1024 files open, and one that can't open another serves nobody.
- **The sign-in,** which a VPN's plugin opens to devices outside: after five wrong passwords from an address each waits longer, up to a minute. What comes through a plugin comes from the router's own address, so it never keeps anyone at home waiting (`crates/core/src/api/sign_ins.rs`).
- **The internet:** a VPN's plugin may give a device at home the internet as the router's own traffic. So the firewall drops what comes through a tunnel (UDP 41641) from a group without the internet, or whose internet is off. A plugin that uses another port for its tunnels must have it added (`TUNNEL` in `crates/debian-hal/src/render/nftables.rs`).
- **A ping** from a plugin needs no privilege: the image lets every group ping (`net.ipv4.ping_group_range`).

## Settings and the web UI

**The plugin declares its settings and the core does the rest:** draws them, checks them, keeps them, and offers them over the REST API and, later, the MCP server. A setting has a name, a label, a kind (a switch, a text, a choice, or a set of access groups) and a default. The core stores what the owner changed, as given. A plugin is sent only the settings its version knows, and the default of any the owner never changed, so going back to the version before finds everything as it was. A set of access groups is sent as those groups' names and subnets, and the core tells a plugin nothing of the others. It could still find their subnets by itself, in the router's own routes, until its network is confined (below).

**No plugin's code runs in the browser.** A script from the router's own address would act with the owner's session. A plugin whose settings don't fit in such a list needs a page of its own, which is decided with the first one that does.

## Steps

A plugin that is set up in several places, as a VPN is, tells its **steps** with its status ([#402](https://github.com/aquamoth/wrenway/issues/402)): every one of them, in order, done or to do. The sheet lists them under **Set up**, for as long as the plugin runs, so nothing comes and goes when one is done.

- **The next one** is the first that isn't done. It alone shows how, a line for each thing to press or choose, by the names the owner finds there. Its button is the status's link, the sheet's main one.
- **A step that is done says what came of it,** such as "Home can be reached from outside", with a link to try it with. One that is undone again, as when another access group is chosen, is the next one again.
- **They are the plugin's word,** worked out from what it sees each time it is asked: nobody ticks a step off, and the core keeps none.
- **A router from before them** shows the status alone, so its text and link must do without the steps.

## Filters

A plugin may have the router refuse names to some access groups ([#383](https://github.com/aquamoth/wrenway/issues/383), [ADR 0024](../adr/0024-a-plugin-names-what-to-filter-and-the-router-filters.md)). It says so with its status, in `filter`:

| Part | What it says |
| --- | --- |
| `groups` | which of its settings has the access groups it is for |
| `lists` | the lists of names to refuse, at most 10, each with the `https` addresses it is at, tried in order |
| `refused`, `allowed` | names of its own, such as those an owner wrote: refused, or answered whatever a list says |
| `instead` | names answered as another, such as a search engine's as its safe one |
| `unreachable` | addresses those groups can't reach, such as those of public resolvers |

A name stands for all under it, and the nearest one decides. **The plugin filters nothing itself**, and hears of no lookup. Nobody does: the router keeps no attempt.

**The core fetches the lists** once a group is chosen, each night after that, and by day when one is three days old. A list has a name on each line; what comes instead of one, such as a web page, isn't used, and the next address is tried. All of a filter's lists together have at most a million names. They are files beside the core's store, erased by a factory reset, and gone from the disk when the plugin is erased.

**What holds when:**

| When | What is refused |
| --- | --- |
| The plugin stops, hangs or is updated | the same as before |
| A group is chosen or taken away while it doesn't run | goes by the setting, at once: the core knows which setting it is |
| A list can't be fetched again, or what came isn't one | the last good one |
| The first list hasn't come | the plugin's own names alone, and the pages say so |
| An update names lists at other addresses | the lists before too, until all the new ones have come |
| The router starts, with or without the internet | the same as before, from before any device gets through |
| The resolver can't take it | what it took last since the router started; it is tried again, and the pages say so |
| The plugin is removed, or no group is chosen | nothing |

**What the owner sees** is the router's word, since the plugin can't know: its State is "Fetching the list…", "The list couldn't be fetched", "The list couldn't be used" or "Taking effect…" until the resolver goes by all of it, and then what the plugin says, such as "On for Kids". Under it is the list, with how many sites it has and from which day. A filtered group's sheet has a row with the plugin's name, and what is wrong while something is; a tap opens the plugin.

**A plugin that filters counts the resolver's memory as its own** in what it says it needs: about 0.55 MiB for each thousand names.

**Family filter (HaGeZi)** is the first (`plugins/family-filter-hagezi`). It refuses adult sites and the ways around it, which are resolvers over HTTPS, VPNs, proxies and Tor, by [HaGeZi's lists](https://github.com/hagezi/dns-blocklists). Safe search is a switch: Google, Bing and DuckDuckGo answer with theirs, and search engines without one are refused. An owner writes sites that are always allowed, a VPN too, or also blocked.

## Versions

- **The plugin interface** is at version 3. Version 2 is version 1 and a manifest that says what the plugin needs, and version 3 is that and a status that says what to filter: a router of the version before would pass either over. Within a version there are only additions that an older router or plugin passes over: new optional fields and new calls. A new kind of setting or of need, or a new way for a plugin to be (`Health`), raises the version, for an older router couldn't read either. A router offers the versions it knows; the index tells which a plugin needs, and one that doesn't fit isn't offered.
- **After an upgrade of Wrenway** a plugin whose interface version is gone is fetched again in one that fits, by itself. A plugin needs nothing else of the image, so nothing else ties the two. The first Wrenway that drops an interface version must, before it is installed, fetch the versions that fit and name the plugins that have none: not built, since every version there was is still taken ([#409](https://github.com/aquamoth/wrenway/issues/409)).

## Left for later

- **Adoption plugins.** The adoption drivers are in crates of their own ([ADR 0011](../adr/0011-adoption-drivers-live-in-their-own-crates.md)); moving one out needs a second interface, `Adoption1`, and a way for a plugin to reach a device through the HAL's relays.
- **Network powers** (ADR 0017). [Tailscale's plugin](../plugins/tailscale.md) needs none: tailscaled runs without a network device. A VPN that carries an access group's traffic *out* does: a namespace with a device the HAL makes, a way for a group's traffic into it, the group's DNS through it, and nothing going around it when it is down.
- **Several builds of a plugin for one processor,** of which the router takes the largest that fits ([#412](https://github.com/aquamoth/wrenway/issues/412)): built with the first plugin that has them.
- **A quota on each plugin's data,** in bytes and inodes. systemd sets one from version 258 (`StateDirectoryQuota=`); Debian 13 has 257.
- **A word to a plugin before Remove,** so that it can sign the router out where the owner signed it in. Tailscale's leaves a machine in the owner's list, which the owner deletes there.
- **The devices outside in the web UI.** What comes in through Tailscale is the router's own traffic, in no access group.
- **What later plugins need from the firewall:** ways in from the internet with a port registry ([#377](https://github.com/aquamoth/wrenway/issues/377)), runtime sets, an inspect hook, a certificate store.
- **Third-party plugins**, and the owner approving their keys. Whether what guards against mistakes is enough for them is decided then.
- **Installing from a file.**
- **A plugin's data in a backup** of everything ([#400](https://github.com/aquamoth/wrenway/issues/400)).
