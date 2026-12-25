# An OpenWrt access point gets each device's VLAN in a list

**Status: accepted** ([#434](https://github.com/aquamoth/wrenway/issues/434)), 2026-12-25.

The router's RADIUS server tells an access point which group VLAN a device belongs on. OpenWrt's own images come with `wpad-basic-mbedtls`, which has no RADIUS client, so an access point adopted as it came kept everyone on the untagged LAN, with weak separation, until the owner replaced that package by hand.

**The router hands an OpenWrt access point without a RADIUS client the list of hardware addresses with each one's group VLAN. A device not on the list is on Untrusted's VLAN.** The basic package reads a VLAN from hostapd's address list (`accept_mac_file`), which UCI writes from `maclist`. Nothing is installed, and a firmware upgrade keeps it, since it is only settings. An access point that has the full `wpad` goes on asking RADIUS.

**The price:** hostapd reads a changed list only by starting the network again. When any device changes group, every device on those access points drops and joins again. The owner accepted a short drop. A new device in Untrusted isn't on the list, so it drops nobody.

Measured with OpenWrt 25.12.6 and its basic package on a real 2.4 GHz radio, one access point: the network itself is back in about a second, and the rest is each device finding it again. An iPhone took 3 seconds, an Android phone 5 to 6 (once 22), a Linux computer 1 to 11. After four drops in two minutes the Android phone went to another network it knew. A phone that changed group had its new address after 10 to 12 seconds. The Linux computer didn't always ask for a new one after so short a drop, and then had it when its lease ended, within 4 minutes, as behind a switch that doesn't authenticate devices.

## Considered options

- **Key files** (`wifi-station` sections, a password and VLAN for each address): they place devices too, but a changed file didn't reach a WPA3 device, which came back on its old VLAN, and the list says the same with less.
- **Install the full `wpad`:** nobody drops, but it replaces the package that runs the Wi-Fi, UCI's rollback can't undo it, and a firmware upgrade takes it away again.

## Consequences

- The list doesn't depend on the password, so a password of its own for each device stays possible: `wifi-station` sections beside it.
- A copied hardware address gets the VLAN of the device it was copied from, as it does with RADIUS.
- WPA3 ([#418](https://github.com/aquamoth/wrenway/issues/418)) isn't served. If it is one day, WPA3's fast handover (`FT-SAE`) has to stay off: it carries the old VLAN from one access point to the next.
