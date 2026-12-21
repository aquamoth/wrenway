# A chain of switches is adopted nearest the router first, placed by bursts

**Status: accepted** ([#221](https://github.com/aquamoth/wrenway/issues/221)), 2026-12-12. The owner tried it in the lab: the map showed the chain right before adoption, and accepted it.

A switch may sit behind another switch: a chain on one port of the router. Before it is adopted, a factory-fresh OpenWrt switch has no forwarding table the router can read. It answers no SNMP, and at its first boot its ubus tells its ports and their counters but not who is behind each. Both switches of a chain answer at the same first-boot address. So the router can't tell from what it reads which switch is behind which, and adoption can go wrong if the owner picks the wrong one first.

**The router places what is behind a switch with no forwarding table by bursts, and adopts a chain nearest the router first. It refuses any other order.**

- **Placing.** The router sends a short burst toward one address at a time and watches every port's sent-packet counter on every readable switch on that box port. The port whose count rises by the burst, while every other port's barely moves, is where that address is. Toward a switch at its first-boot address, the burst is ubus calls through the HAL's relay to that switch alone. Toward anything else online with an address, it is UDP datagrams to the discard port. A burst runs only for an address that isn't placed yet or may have moved: it was heard anew, a port's carrier changed, or a switch was found on that port. One burst at a time, and none while an adoption runs.
- **The order.** A switch is offered only when every switch between it and the router passed its check. Otherwise Adopt is refused with `out_of_order`, which names the switch to adopt first by its name on the map. While a switch on that box port is placed nowhere, none there is offered (`placing`): the router waits rather than guesses.

## Why nearest first

- **The way up must carry the Infrastructure VLAN.** An adopted switch moves its management onto the Infrastructure VLAN, tagged on its uplink. A fresh OpenWrt switch in front of it carries its LAN's VLAN alone and drops those frames, so the adopted switch never gets its lease and the router loses it. The behaviour suite shows it on real OpenWrt containers (`crates/behaviour/tests/behaviour/chain.rs`).
- **The nearer switch's ports must be known.** The port toward the next switch must become a trunk when the nearer one is adopted. The router knows that port only from the map, so it must place the farther switch before it adopts the nearer one.
- **It reaches the farther one either way.** Adopted, the nearer switch keeps its LAN's VLAN untagged on that trunk. So the farther switch, still fresh, is still reached at its first-boot address through the relay, and still placed by bursts. The behaviour suite shows that too.

## Considered options

- **Farthest first:** it needs no trunk on the nearer switch until last, but its management is cut off at once, as above. It works only if the nearer switch already carries every VLAN, which a fresh one doesn't.
- **Any order, with the router fixing up afterwards:** the farther switch would sit unreachable until the nearer one is adopted, and an adoption that can't confirm itself is undone (ADR 0005). That is more steps that can fail, for no gain to the owner.
- **Reading a forwarding table from the switch:** a factory-fresh switch's ubus tells no bridge's learned addresses. Once adopted, it gets packages that read its table (ADR 0015), and bursts stop for it; before that, bursts are all there is.
- **Receive counters rather than sent ones:** the uplink sees every burst arriving, and a port behind which a device sits sees it leave. Sent counters on the far port tell where it went; received ones tell only where it came from.

## Consequences

- Each placing burst costs at most 60 one-byte datagrams (or 30 ubus calls toward a fresh switch), plus three counter reads on each watched switch, and runs only when something may have moved. With nothing new it costs one sign-in and one counter read per watched switch per reading (every two minutes).
- A device with no IPv4 address, or offline, isn't placed by a burst. It hangs off the switch with no port until it is.
- On real switch hardware the ports' counters may leave out frames the switch chip forwards on its own. The lab's switches forward in software. That has yet to be checked on hardware.
