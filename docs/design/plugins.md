# Plugins

What a plugin is and when the appliance gets one, as settled by [Grilling: the plugin architecture](https://github.com/aquamoth/wrenway/issues/31). How plugin parts reach the HAL and the OS is in [`hal.md`](hal.md) and [ADR 0002](../adr/0002-only-the-hal-is-privileged.md). Vocabulary is in [`CONTEXT.md`](../../CONTEXT.md).

## Principles

- **Features start in the core.** New features are written in the core, where they are quick to change, and moved out into plugins later, only when that pays off. YAGNI decides.
- **What may become a plugin.** A feature can be a plugin when it brings third-party software, talks to hardware or services outside the box, or only some households want it. What the daily view and first boot need stays in the core: accounts, devices and access groups (Untrusted, Visitors and the black hole included), reachability, pauses, schedules and overrides, the Wi-Fi code, the WAN, revisions, the confirm window and the lockout rules, and the MCP server.
- **No built-in plugins.** A feature belongs to the core or to a plugin. The HAL and the store are parts of the core with swappable implementations, not plugins.
- **The plugin host grows with real plugins.** It offers only the hooks some plugin needs, and nothing is designed ahead of the first plugin that uses it.

## When plugins arrive

- **None at runtime yet.** Tailscale and WireGuard start in the core. tailscaled is still an OS component that the HAL installs and runs in its own network namespace (see [`hal.md`](hal.md)).
- **Adoption drivers already live in crates of their own** (`crates/drivers/*`), behind the model-agnostic, serialisable `wrenway-adoption` interface ([ADR 0011](../adr/0011-adoption-drivers-live-in-their-own-crates.md)). They are still compiled into `wrenway-core`'s binary at startup for now; when the plugin host arrives, each driver crate can wrap its `Driver` implementation in an `Adoption1` Varlink service without being redesigned.
- **The first runtime plugin is an adoption plugin**, well before 1.0. The plugin host is built then, with the hooks an adoption plugin needs.
- **Third-party plugins** come later, once the hooks have settled.

## What is already fixed

These hold for the first plugin, from [Prototype: how plugins, the core, the HAL and the OS fit together](https://github.com/aquamoth/wrenway/issues/33) and [Grilling: the HAL contract](https://github.com/aquamoth/wrenway/issues/16):

- **A plugin service is an unprivileged process** of its own that talks to the core over Varlink, never to the HAL. Every call has a time limit, and a plugin that crashes or hangs fails alone.
- **The core declares every hook.** Plugins don't declare hooks for one another and don't depend on one another.
- **An OS component is a signed sysext** that the HAL installs in the writable plugin area and whose daemons it runs. An adoption plugin needs none.
- **A plugin's settings are an opaque blob** in the store and in each revision, with the plugin version that wrote it. Migrating an old blob is the plugin's job.

## Releases and versions

- **Official plugins are downloaded, never part of the image**, so a low-memory platform carries only what it uses.
- **They release on their own schedule.** The project signs each one and lists it in a signed **plugin index** next to the image releases: its versions, the switch and access point models it adopts, and the hook versions it needs.
- **Finding a unit finds its plugin** by looking up the unit's model in the index, then downloads it. Without internet nothing is adoptable; the unit is set up by hand or skipped, and adopted once the appliance is online (see [`first-boot.md`](first-boot.md)).
- **Plugin hooks are versioned one interface at a time**, such as `Adoption1`, with the major version in the name and only additive changes within a major, as in `/api/v1`. A plugin runs on a core that offers every hook version it needs.
- **The HAL keeps one contract version**, because it ships with the core (see [`hal.md`](hal.md)).

## Left for the first plugin

Settled when there is an actual plugin to develop:

- how plugin updates install, and whether a failing update falls back;
- the hooks an adoption plugin needs, from the adoption work;
- what a plugin adds to the web UI, if anything;
- the kinds of plugin data beyond settings: secrets, state outside revisions, caches;
- what a rollback does across a plugin upgrade or removal;
- trusting third-party plugins, and unsigned plugins in developer mode.

Later plugins bring their own hooks, as listed under Room to grow in [`hal.md`](hal.md) and in [Research: OPNsense and pfSense plugins against the proposed plugin architecture](https://github.com/aquamoth/wrenway/issues/32): ways in from the internet with a port registry, runtime sets, an inspect hook that lets traffic through when the inspector fails, block lists as DNS data, and a certificate store.
