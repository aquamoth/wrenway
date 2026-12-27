# A group's code opens the door for new devices

**Status: accepted** ([#451](https://github.com/aquamoth/wrenway/issues/451)), 2026-12-25.

A device the router doesn't know lands in Untrusted, and someone moves it from there. The owner wanted one step: show a code on an access group's page, scan it with a new phone, and the phone is on the Wi-Fi and in that group.

**The code is the household's ordinary Wi-Fi code. While a page shows it, the door is open: each device the router has never seen that joins the network goes straight into that group.** The page says who came, each with Undo, and History says who let the device in. The door closes when the page is done with it or goes away, and after five minutes at most. From then on the same code only leads to Untrusted, also one somebody photographed.

**The price:** the router goes by when a device comes, not by which code it scanned. Any other device that is new to the router and has the Wi-Fi password, or a cable, goes into the group too if it comes in those minutes. The owner accepted that, because the page shows it at once and Undo puts it in Untrusted.

What stays as it was: a device nobody lets in has Untrusted's rules, throttle and all, also while the door is open and its address is already the group's. A device the router has seen before is never moved by the door, only by hand; one the owner has forgotten is new again until it gets its next address ([#471](https://github.com/aquamoth/wrenway/issues/471)). The next day the phone is in its group because the router knows it, not because of the code.

## Considered options

- **A password of its own in each code**, so only the phone that scanned it gets in. It has to work on every access point the household may have, since the phone may join through any of them. OpenWrt can give a password a VLAN. The Zyxel NWA50AX PRO can't on its own firmware ([#302](https://github.com/aquamoth/wrenway/issues/302)), the box's own radio wasn't tried, and phones take only one password for a WPA3 network ([#418](https://github.com/aquamoth/wrenway/issues/418)). In a home with both kinds, the phone would work in one room and not in the next. The phone would also keep that password, so the router would have to serve it for as long as the phone is in the house.
- **Ask before each device**: the page says "a new phone came" and waits for a tap. It is safer, but it is the second step the owner wanted to be rid of.
- **A page the code leads to**, where the phone is let in. A phone's camera takes one thing from a code, so it would be a second code, after the Wi-Fi one.

## Consequences

- No access point needs to know of it, so it works on all of them and takes no driver. A device's first address is already in the group's subnet, and RADIUS answers with the group's VLAN.
- On an OpenWrt access point without a RADIUS client ([ADR 0022](0022-an-openwrt-access-point-gets-each-devices-vlan-in-a-list.md)) a new device joins on Untrusted's VLAN and is moved right after: only that device drops and rejoins on its new group's VLAN, while every other device on the access point stays connected.
- There is one door at a time, in memory only: a restart of the core closes it.
