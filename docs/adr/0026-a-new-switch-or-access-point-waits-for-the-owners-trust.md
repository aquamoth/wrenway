# From Activate on, a new switch or access point waits for the owner's trust

**Status: accepted** ([#487](https://github.com/aquamoth/wrenway/issues/487)), 2026-12-27. Amends [ADR 0003](0003-switches-and-access-points-reached-by-cable-are-trusted.md).

A switch or an access point says itself that it is one. ADR 0003 trusted every one reached by cable from the moment it was found, so any device on a cable, or behind an access point, could leave Untrusted by saying so, and got its port the VLANs of every group. That made Untrusted a habit rather than a limit, for the very devices it is there for.

**During setup everything found is trusted at once, as before: the owner is there, plugging it in. From Activate on, a new one waits until the owner presses Trust.** Until then it has only what Untrusted has:

- its own traffic gets Untrusted's rules, and its port on the box, or on an adopted switch, carries no VLAN but the port's own;
- nothing it says of its cables changes the role of a trusted switch's port;
- it is asked what it is with the community `public` alone: the router's own SNMP community isn't sent to it, nor any password the router keeps;
- it isn't adopted, upgraded or set up.

Devices behind it keep working, untagged, each with its own group's rules, as behind an unmanaged switch.

**The owner is told on Home**, in an amber card beside the untrusted devices' ("1 switch to trust"), which opens its sheet. **Trust** is there, and once pressed **Adopt** takes its place: two presses, since what Adopt can do is known only once the router has read it.

**What was trusted stays trusted.** One found before Activate, or before the upgrade that brought this, doesn't wait. Neither does one the router has adopted, or began to and may try again, whenever it was found: the router holds its password and checks its identity.

## Considered options

- **Keep trusting by cable ([ADR 0003](0003-switches-and-access-points-reached-by-cable-are-trusted.md))**, and call Untrusted a convenience. The router would then promise less than its name for the group says.
- **Trust the ones that prove what they are**, by a certificate or their firmware's answers. No switch or access point in a home has an identity the router could check before its adoption: whatever a real one answers, another device can.
- **Trust, but give the port its VLANs only at Adopt or once a check passed.** One set up by hand needs its VLANs before its check can pass ([#191](https://github.com/aquamoth/wrenway/issues/191)), and the community would still go to anything that asks.
- **One press, Adopt, for both.** It would sign in to something the owner hasn't approved to find out whether it can be adopted, and one set up by hand has no Adopt.
- **Wait during setup too.** It is the press [#203](https://github.com/aquamoth/wrenway/issues/203) took away, in the few minutes when everything plugged in is the owner's.

## Consequences

- Whether one was found from Activate on is an observation, `found_after_activate` (migration 0022), 0 for every item found before. `infrastructure_spec` is the one place that decides trust from it; `status.needs_trust` says one waits.
- The port roles of trusted switches are worked out from a wiring without the untrusted ones (`Wiring::relied_on`). The map still draws where everything was heard.
- A new access point after Activate brings the household's Wi-Fi in when it is trusted, no longer when it is found.
- A rollback or a restore to before a Trust makes one set up by hand wait again. One restored onto another router that is activated already needs its Trust once.
- **Finding a fresh OpenWrt still signs in to it**, with OpenWrt's own empty first-boot password, before Trust, as [ADR 0005](0005-adoption-confirms-itself-and-the-router-keeps-the-credentials.md) excepts ([#219](https://github.com/aquamoth/wrenway/issues/219)): that is how the router tells it as a switch or an access point. No secret is sent, and nothing on it is changed.
- **Two limits stay.** The router knows an item set up by hand by its hardware address, which another device can copy, as it knows every device ([#435](https://github.com/aquamoth/wrenway/issues/435)). And a port that leads to a trusted switch or access point carries the VLANs to whatever is plugged in there: who can reach that cable can reach them. Both take more than saying what one is.
