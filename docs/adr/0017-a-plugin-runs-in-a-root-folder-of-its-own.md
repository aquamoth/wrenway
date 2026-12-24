# A plugin runs in a root folder of its own, not as a system extension

A plugin is one signed file: a manifest and the programs it lists. The router unpacks it into a folder on `/var` and runs its one program, `plugin`, as a systemd service whose root folder that is (`RootDirectory=`), as a user of its own, with no capabilities. A third-party program a plugin needs, such as `tailscaled`, is one more file in the plugin, started by the plugin itself.

This replaces the system extensions (sysext) of [Research: plugin OS components on a read-only appliance image](https://github.com/aquamoth/wrenway/issues/29) and the "OS component" part of [Prototype: how plugins, the core, the HAL and the OS fit together](https://github.com/aquamoth/wrenway/issues/33). What stands from both: the HAL installs a plugin and starts and stops it, the core decides, a plugin never talks to the HAL, and only the HAL is privileged ([ADR 0002](0002-only-the-hal-is-privileged.md)).

## Why

- **One bad plugin harms only itself.** systemd merges every extension into one overlay on `/usr`, and one it can't take aborts the merge, so every plugin disappears. Folders share nothing.
- **Nothing restarts.** A plugin is installed, updated and removed while the router routes. Refreshing extensions takes them all away for a moment.
- **The system stays as it is.** An overlay on `/usr` hides the disk it came from, which `wrenway-var-generator` and the HAL look for: the next `daemon-reload` would take an installed router for a live one.
- **It survives upgrades of Wrenway** by carrying all it needs. It depends on the kernel and on the plugin interface's version, never on the image's libraries, so there is no `SYSEXT_LEVEL` to match.
- **One kind of key.** The release keys of [ADR 0014](0014-upgrades-are-signed-files-tried-once-by-the-platforms-own-boot.md) sign plugins too. Extensions would need X.509 certificates beside them, and `libcryptsetup` in the image, and the Raspberry Pi's kernel can't check their signatures.
- **It was tried.** Tailscale's own static programs ran this way in a Debian 13 container, without capabilities or a TUN device, and gave a link to sign in with; a broken plugin beside it failed alone, and a new version was swapped in live.

## Consequences

- A plugin's programs are static, or bring their libraries. Ours are built for musl.
- The files are checked against the signed manifest whenever the HAL starts the plugin, not at every read as dm-verity does. Changing them in between takes root, which could change anything on `/var`.
- Nothing is shared between plugins, so two that need the same library both carry it.
- A plugin uses the box's own network: it may reach the internet and the home's devices, switches included, as the box itself may, and the router's own web UI and resolver, as a device at home may; it can't take the router's own ports. It can read the router's routes and neighbours, so it can learn of every subnet at home. Its user, folder, memory, system calls and number of connections are limited so that a plugin that goes wrong can't take the router with it. Nothing here is meant to hold a hostile one: a plugin is signed as the router's own programs are.
- A plugin that needs network powers (a TUN device, routes, a kernel WireGuard interface) can't have them yet. The way there stays the settled one: a network namespace of its own, connected by the HAL. The first plugin that needs it brings it.
- A kernel module can't be a plugin. It belongs in the image.

## Alternatives

- **System extensions:** above.
- **`RootImage=`,** a file system image per plugin: as separate as a folder, and dm-verity could check it, but it needs loop devices, which the behaviour suite's containers don't have, and a tool to make file systems wherever plugins are built.
- **Containers (podman):** an engine many times the size of any plugin, to do what systemd already does.
- **Debian packages:** `/usr` is read-only, and packages tie a plugin to the image's versions, which is what breaks pfSense's and OPNsense's plugins at upgrades ([research](https://github.com/aquamoth/wrenway/issues/374)).
