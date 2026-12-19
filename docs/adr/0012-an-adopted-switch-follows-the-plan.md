# An adopted switch follows the plan, in a loop of its own

**Status: accepted** ([#259](https://github.com/aquamoth/wrenway/issues/259)), 2026-12-19. The owner settled the decisions on the issue.

An adoption sets a switch's VLANs and ports as the plan has them at that moment. The plan moves afterwards: an access point is plugged in behind a port, a group gets a VLAN, a switch goes into the Black hole, a change is reverted. Until now an adopted switch kept what its adoption set. Each port that then differed was an anomaly on it, and its check failed. A unit plugged in behind it waited on "Check … first.", which only a change made by hand could settle.

**The router keeps each adopted switch to the plan itself, in a loop of its own, as it keeps the household Wi-Fi on an adopted access point.**

- **The loop** (`Engine::keep_switches`). It looks at every adopted switch whose model's driver sets its ports (`PortsSupport::Follows` in its manifest) when the plan may have changed, and every minute. A switch is due when the router never set it to the current plan, when a port reads back otherwise, or when it is back online. Then the loop calls its driver (`Driver::configure_ports`). A check reads the switch first and does the same, so a port set by hand is put back. Nothing joins or waits on the confirm window. A reverted change changes the plan back, and the switch follows it back.
- **It never cuts the path.** Switches nearest the router go first, one at a time. On each, the driver adds before it removes. A change that takes the switch's management off its way to the router (`PortsPlan::keeps_its_way`) is refused before anything is sent.
- **One that doesn't answer** shows "Updating its ports…" and is set once it answers. Nothing waits on it, and no check fails because of it.
- **One that answers and fails**, or whose model can't take the change, keeps why. Each of its ports that differs is a `vlan_settings` anomaly again, whose fix says what to do by hand.
- **Adoption in order follows from it.** An adopted switch that follows holds a unit behind it only while one of its ports on that way isn't set yet, never on its check. So a unit behind an adopted switch's port is offered once that port is a trunk.
- **The last known placement of an adopted unit is kept in the store** (`held_links`). A restart while one is unplugged doesn't undo its port. Once it shows up elsewhere, its new port gets what it needs, and its old port goes back to what the wiring says.

## Per driver

Each driver sets ports over its own channel, through the forms and calls its adoption already uses. No request is guessed, since a driver must survive a firmware upgrade.

- **GS1900.** Its SNMP community is read-only. The driver adds a read-write community of its own through the communities form, sets the VLANs, port lists and PVIDs over the standard Q-BRIDGE MIB, turns disabled ports down, removes that community and checks it no longer answers, then saves. Its VLAN and port pages were never captured, so they are not used.
- **GS108T.** Its VLAN and membership forms, as its adoption drives them, in two passes: first it adds what is missing, then it sets each membership exactly. It has no captured form to delete a VLAN, so a VLAN the plan no longer has stays on it. It can't turn a port off, so a disabled port is refused, an anomaly.
- **OpenWrt** (switch build). UCI over ubus, as its adoption stages it, applied with OpenWrt's own rollback. It is confirmed only once the switch answers a fresh session again.
- **OpenWrt** (access point build), **Zyxel NWA**: not set. The Zyxel has one port, its uplink (`PortsSupport::OnePort`). The OpenWrt access point bridges its Wi-Fi on its LAN's VLANs, which this change leaves alone.

## Considered options

- **Part of the changeset, confirmed with it:** a switch that doesn't answer would hold the confirm window open, or revert the owner's change, for something the owner didn't do. The loop leaves it until it answers instead.
- **The owner sets it by hand, guided by the anomaly:** this is what the router did before. It left a unit behind the switch waiting on a change only the owner could make.
- **Every adopted switch at every tick:** a GS108T allows one web session at a time, and the owner may be using it. The loop calls a driver only when something says the switch differs.

## Consequences

- The GS1900's read-write community lives only while the driver sets the ports, a few seconds. If the router stops meanwhile, the next round removes any community it left behind before it adds another.
- A GS108T keeps VLANs the plan no longer has, harmless and named `ww{id}`.
- The GS1900 form that adds a read-write community, and its options, came from the driver's own fake, not from a capture. A capture from the real firmware is still needed.
