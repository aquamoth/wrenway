# Wrenway on OpenWrt

Wrenway for a home router's own hardware: OpenWrt underneath, the HAL, the core and the web UI on top ([ADR 0019](../adr/0019-a-home-routers-own-hardware-runs-openwrt-underneath.md)). The one box there is an image for is the Linksys EA7500 v2. It has run in emulators only; how to put it on a real box, and the way back, are in [#373](https://github.com/aquamoth/wrenway/issues/373).

## The image

```sh
cargo xtask image --ea7500           # target/image/wrenway-ea7500-shipped-{factory,sysupgrade}.bin
cargo xtask image --ea7500 --debug   # target/image/wrenway-ea7500-debug-{factory,sysupgrade}.bin
```

It needs rootless podman, `curl` and `pnpm`, on Linux. The first build takes about six minutes and fetches OpenWrt's compiler and image builder into `~/.cache/wrenway/openwrt/`; later ones take under two.

- **`sysupgrade`** goes on a box that runs OpenWrt or Wrenway already, over SSH: `sysupgrade -n FILE` starts anew, without `-n` it keeps Wrenway's state (`/etc/wrenway`). **`factory`** is for Linksys' own web page.
- **The debug image** has SSH for root on the LAN, with the keys the other debug images take ([`image.md`](image.md)). For a box with no console, it keeps the log of the last four boots in `/root/boots/`, and if Wrenway doesn't answer four minutes after a start, it stops Wrenway and opens SSH on LAN port 1 at 192.168.1.1 (`wrenway-rescue`).
- **What goes in** is in `image/openwrt/`: `packages.txt` (a leading `-` leaves one of OpenWrt's own out), `services-off.txt` (OpenWrt's services that don't start at boot, since the HAL does their work), `files/` at their paths in the image, and `debug/`, laid over them in the debug image. A model whose ports the general rule can't find has a table in `files/usr/lib/wrenway/boards/<board>/ports.conf`.
- **To follow a new OpenWrt release**, change `RELEASE`, `FROM` and the two files with their hashes in `xtask/src/openwrt.rs`, and the root filesystem in `crates/behaviour/container/openwrt/Containerfile`.

## Where things are on the box

| What | Where |
| --- | --- |
| The store and the certificate | `/etc/wrenway/`, on the flash |
| The usage | `/tmp/wrenway-usage/`, 16 MB in memory, of which it takes half: gone when the box restarts |
| The leases | in memory; a device asks for the one it had |
| The log | in memory, 256 KB: `logread` |
| The services | `/etc/init.d/wrenway-hal` and `wrenway-core`; the daemons are procd's too, defined by the HAL |

Nothing that is written over and over goes on the flash. To see what does: `find / -xdev -type f -mmin -10`.

## Tests

`cargo xtask test openwrt` runs the behaviour suite with an OpenWrt box in place of the Debian one, about as long as `cargo xtask test behaviour`. Run it before merging a change to the HAL's edges or to `image/openwrt/`. It needs Rust's musl target (`rustup target add x86_64-unknown-linux-musl`) and a C compiler for musl: `musl-gcc` (on Debian and Ubuntu, `sudo apt install musl-tools`), or another that `CC_x86_64_unknown_linux_musl` names.

One module: `WRENWAY_BEHAVIOUR_BOX=openwrt cargo test -p wrenway-behaviour contract`.

A test that is for one of the two asks `Os::of_this_run()`; the plugins' own tests pass at once on OpenWrt.
