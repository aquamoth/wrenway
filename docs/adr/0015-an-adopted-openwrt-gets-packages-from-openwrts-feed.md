# An adopted OpenWrt gets packages from OpenWrt's feed

**Status: accepted** ([#214](https://github.com/aquamoth/wrenway/issues/214)), 2026-12-21.

Root's ubus session on an OpenWrt can't read the bridge's forwarding table, so the router can't see who is behind which port. Bursts (ADR 0009) place only devices that are online and have an IPv4 address, one burst at a time. Over ubus, root can call only what LuCI's ACLs allow. It can't add an ACL file. It can install packages through LuCI's package manager, as LuCI's Software page does.

**The router installs OpenWrt's own packages on an adopted OpenWrt, switch or access point, when it needs them. Here that is `ip-bridge` and `luci-app-commands`, and the router reads the forwarding table with `bridge -j fdb show`, run as a LuCI custom command; and `kmod-nft-bridge`, the bridge filtering that the DHCP and IPv6 guard ([#313](https://github.com/aquamoth/wrenway/issues/313)) loads its rules with, which OpenWrt's images leave out.**

- **Only from OpenWrt's feed.** The switch downloads the packages itself, so OpenWrt's signature on the feed's index vouches for them. apk refuses a package uploaded on its own (`UNTRUSTED signature`), so the router can't supply one, and it never installs a package of its own.
- **Installed on sight.** A read that finds a package missing installs what is missing in the background, never while the router changes the switch's settings, and after a failed install not again for 10 minutes. That happens on the first read after adoption, and again after a firmware upgrade has wiped them. The read never waits for the install, and a failed install fails nothing. Until the packages are in, bursts place what is behind the switch.
- **The Infrastructure network reaches the internet before Activate too.** Otherwise a switch adopted during setup couldn't reach the feed.
- **One more for upgrades** ([ADR 0021](0021-the-router-upgrades-what-it-adopted.md)): `luci-app-attendedsysupgrade`, LuCI's own upgrade page, which OpenWrt's published images have, on a device that can't list its packages without it, and only once there is a newer version for it.

**Amended** ([#417](https://github.com/aquamoth/wrenway/issues/417)), 2026-12-24: `iperf3` too, for a speed test between the router and an adopted OpenWrt access point. It is installed when the owner first tests that one, not on sight, since most are never measured, and the test waits for it. A failed install fails the test, which says why.

**Amended** ([#421](https://github.com/aquamoth/wrenway/issues/421)), 2026-12-29: measuring the Wi-Fi's coverage needs the custom commands' packages on an access point too. They are installed when someone first measures, if a speed test hasn't already. An access point where that fails is left out, and tried again.

## Considered options

- **Bursts alone:** no software is added, but a silent device, or one with no IPv4 address, is never placed, and every move costs a burst.
- **An ACL or rpcd plugin of the router's own:** root's session can't write one, and apk refuses an unsigned package.
- **The router serves the packages:** apk won't install an uploaded package, so the router would have to mirror OpenWrt's signed index. That is a feed relay to build and keep current for each release and architecture.
- **`lldpd`:** it shows LLDP neighbours, not the forwarding table. Bursts already place chains of switches.
- **Install only after Activate:** a switch adopted during setup would go on with bursts until some later event.

## Consequences

- An adopted OpenWrt carries about 100 KiB more, and a software-bridged one (x86/64) its bridge filtering module too, and LuCI's Custom Commands page lists the router's command, `Forwarding table (Wrenway)`.
- Reading the table costs one LuCI sign-in, one page for the session's token and one command per reading. In return, the bursts toward devices behind that switch stop. Its uplink is still found by a burst: in the table the router is one address, and a device that talks only to its neighbours is as many.
- With no internet, the switch is placed by bursts until a later read installs the packages.
