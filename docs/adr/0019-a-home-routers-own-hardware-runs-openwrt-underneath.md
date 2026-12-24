# A home router's own hardware runs OpenWrt underneath, and the same HAL

**Status: accepted** ([#373](https://github.com/aquamoth/wrenway/issues/373)), 2026-12-24. Tried in emulators only; the first real box, a Linksys EA7500 v2, waits for its owner.

Wrenway is to run on boxes OpenWrt runs on, beginning with a Linksys EA7500 v2: a 32-bit MIPS processor at 880 MHz, 256 MB of memory and 128 MB of flash. Debian has no port for it, and would fit neither its memory nor its flash.

## Decision

- **OpenWrt underneath, Wrenway on top.** Its kernel, drivers, init (procd) and packages; not its network configuration (netifd), its firewall or its DHCP server's settings.
- **One HAL for both systems.** The Debian HAL finds out as it starts whether it runs on OpenWrt (`platform.rs`). What it renders and reads back is shared; only the edges differ, where Debian has systemd, networkd and the journal (`crates/debian-hal/src/openwrt/`). The behaviour suite runs with its box on either.
- **A built-in switch's ports never join a bridge.** The switch chip would pass traffic between them by itself, past the firewall. Each port gets a device of the HAL's own on top, and that joins the bridge, so everything between two ports goes through the processor. What it costs in speed is to be measured on the box.
- **The flash holds what the owner set, and nothing that is written over and over.** The usage is kept in memory (`--usage-in`), the log is in memory, and a lease that is renewed with nothing new in it isn't written (on every box: `SEEN_EVERY` in the store). The usage starts over when the box restarts, until it can be kept on a USB drive ([#407](https://github.com/aquamoth/wrenway/issues/407)).
- **No plugins.** They need systemd, more disk, and a build for the processor. The HAL says so in its handshake, and the web UI offers none.

## Considered options

- **A HAL of its own for OpenWrt**, over its `uci` settings: a second renderer, readback and suite for the same firewall, DHCP, DNS and Wi-Fi, and OpenWrt's own services deciding beside it.
- **Wrenway as packages for an installed OpenWrt:** whatever the owner had set there would stay in force beside it.

## Consequences

- The image is built by OpenWrt's image builder, not mkosi (`cargo xtask image --ea7500`), and has no A/B slots: it is upgraded over SSH for now ([`development/openwrt.md`](../development/openwrt.md)).
- Rust has no standard library built for this processor, so the image's build makes it, with the release of Rust everything else is built with.
- A program that keeps the time has to use 64-bit time on 32-bit processors (`.cargo/config.toml`).
