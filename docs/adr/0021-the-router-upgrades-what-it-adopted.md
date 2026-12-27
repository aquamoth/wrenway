# The router upgrades the switches and access points it adopted, from their makers' own sites

**Status: accepted** ([#416](https://github.com/aquamoth/wrenway/issues/416)), 2026-12-24.

An adopted switch or access point answers to the router alone, so nobody else keeps its firmware up to date. Its maker knows nothing of the router, and makers offer programs little: OpenWrt has lists and a build service, Zyxel a download page for people, and what a device takes, and how, differs with every one.

## Decision

- **Each router fetches from the maker itself.** OpenWrt's lists and build service; Zyxel's download page, read as a person would read it, and the zip it links to. Wrenway hosts no firmware and passes none on, so nothing needs a licence to be shared, and there is no server of ours to keep. It says only "Wrenway" of itself.
- **A file is good when it is the one its maker's site says**: fetched over HTTPS, from the maker's own server, with the SHA-256 that stands beside it. The device then checks the image itself, as it does one uploaded by hand.
- **For the very device.** Zyxel's versions carry the model's letters, `V7.12(ACGE.1)`, and only a version with the letters the device runs is its own. An OpenWrt image is built for the board the device says it is, with the packages it has: the plain image would lose what the router installed ([ADR 0015](0015-an-adopted-openwrt-gets-packages-from-openwrts-feed.md)). One that can't list its packages gets LuCI's own upgrade page (`luci-app-attendedsysupgrade`), which lets the router list them, once there is a newer version for it.
- **One switch, and the router's own ring.** "Automatic updates" covers the adopted devices too. On **Stable** a device gets fixes within the release line it runs, three days after they are out; on **Nightly** also a new line, in a version its driver was tested with; on **Canary** everything new. The owner can have the rest from the device's sheet.
- **One at a time, at night, the farthest from the router first**, after the plugins and before the router itself. One that fails ends it for the night, and that version isn't installed by itself again on any device of the model.
- **An upgrade has worked once the device is back on the new version, takes the password and shows the identity key the router kept, and passes its driver's check.** Everything the router keeps of it stays as it is, however that goes; its password above all.
- **A driver that can't install says so, and the router tells.** The sheet then shows the newer version, with nothing to press.

## What each takes

| | Finds newer | Installs |
| --- | --- | --- |
| OpenWrt | its lists of releases | an image from its build service, checked and installed through LuCI's own calls, settings kept |
| Zyxel NWA | Zyxel's download page | over the access point's FTP server, turned on for the while, TLS alone, its certificate the one its CLI tells |
| Zyxel GS1900 | Zyxel's download page | its web UI's own upload, over the one of its two images it doesn't run; that one is then chosen to boot, and the switch restarted |
| Netgear GS108T v1 | nothing: Netgear's last version is years old | no |

## Considered options

- **Mirroring the makers' files, or a list of them, on Wrenway's releases.** It would survive a change of Zyxel's page, and cost a licence to pass their files on and somebody to add each version.
- **A setting for each device.** One more thing to look after for each, for a choice hardly anybody makes; one that must stay as it is can be un-adopted.
- **Zyxel's cloud, or its own update check in the access point.** The router turns the cloud off as it adopts it, and would know neither what is installed nor when.

## Consequences

- Zyxel's page may change, and then nothing newer is found until its driver is mended: the sheet says it couldn't be looked up.
- The build service sees which packages an OpenWrt device has, and the router's public address, as it does when LuCI asks it.
- What hangs on a device is offline while it restarts, and what a switch powers restarts with it. By itself that is between 03:00 and 05:00, or in the two hours from the time the owner chose ([#475](https://github.com/aquamoth/wrenway/issues/475)).
- A device that breaks while it is upgraded has to be mended by hand; the sheet says how the upgrade failed and keeps showing its password.
