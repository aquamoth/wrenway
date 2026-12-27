# The owner can untrust any switch or access point, and nobody forgets one

> **Amended 2026-12-27** by [ADR 0026](0026-a-new-switch-or-access-point-waits-for-the-owners-trust.md) ([#487](https://github.com/aquamoth/wrenway/issues/487)): a new one found from Activate on isn't trusted from the moment it is found, but waits for the owner's Trust. Untrust is as below.

Any switch or access point can be untrusted by the owner, whether it is reached by cable or over Wi-Fi ([#208](https://github.com/aquamoth/wrenway/issues/208)). Untrusted, it is back in the state of one nobody trusted yet: its port on the box loses the trunk, its own traffic gets Untrusted's rules, it isn't read with the router's SNMP community, and its sheet has Trust and no hand-setup steps ([#191](https://github.com/aquamoth/wrenway/issues/191)). Trust brings it back. A new one reached by cable is still trusted from the moment it is found ([ADR 0003](0003-switches-and-access-points-reached-by-cable-are-trusted.md)). Only the owner's explicit Untrust overrides that, and the override is kept in the state (`untrusted` in the item's intent), so one the owner untrusted isn't trusted again when it is heard again or after a restart. On a switch's or an access point's sheet, Untrust replaces Forget, and the API has no way to forget one any more: `DELETE /api/v1/infrastructure/{id}` and the operation `forget_infrastructure` are gone. Devices keep their Forget.

We chose this because forgetting something that is online makes no sense: it is heard again at once and comes straight back, which happened on a real box. What the owner meant was "stop trusting it". An untrusted switch or access point that is offline is hidden ([`docs/design/interaction.md`](../design/interaction.md), [#166](https://github.com/aquamoth/wrenway/issues/166)), so untrusting one that is gone makes it go away, which covers what Forget was for.

This reverses the part of ADR 0003 that refused to take trust from one reached by cable (422 `trusted_by_cable`) and named the Black hole as the only way to keep one off the network. The Black hole stays as it is, and still wins over trust.

## Considered options

- **Keep Forget, and keep refusing Untrust by cable (ADR 0003):** the owner's Forget of an online switch undoes itself within seconds, and the Black hole, the only other way out, cuts off everything behind the item too, which is more than the owner asked for.
- **Keep Forget beside Untrust:** two ways to say "not mine" on one sheet, where one of them silently comes back. The hidden offline item covers the case Forget was for.
- **Keep `DELETE /infrastructure/{id}` in the API for other clients:** nothing else uses it. There is no MCP server yet, the router and an inferred switch were never forgotten (`not_set_up_by_hand`), and a rollback or a restore brings back a whole state document, not an operation. A future client gets the same Untrust.
- **Store the owner's Untrust as `trusted: false`:** a stored `trusted: false` counts for nothing by cable (ADR 0003), since an intent is stored whenever the owner renames an item or moves it to the Black hole. A separate `untrusted` tells the owner's choice from that default without a migration.

## Consequences

- **Untrust is a risky change** from Activate on: the item's port loses the trunk, so what is behind it may be cut off, perhaps the owner's own device. `rules::warnings` gives it the warning `untrust_infrastructure`, so it is applied at once and reverts by itself unless a page confirms it in time, as the Black hole does. Trusting it again is not risky. Before Activate nothing is routed, so it is not risky either.
- An untrusted item reached by cable leaves the Infrastructure network. One on DHCP is served as a newcomer: from Activate on it gets an address in Untrusted's subnet at its next lease (before Activate, the LAN's), and goes back to the Infrastructure network's subnet when it is trusted again. That is the address change ADR 0003 avoided for a new item; here the owner asked for it.
- The sheet offers Move to the Black hole and Untrust while the item is trusted, and Trust once it isn't. One the router adopted has neither until the owner un-adopts it ([ADR 0016](0016-an-adopted-switch-is-un-adopted-before-anything-else.md)).
- Nothing adds to `State.forgotten_infrastructure` any more. A state document from before that forgot one still hides it, so a rollback or a restore to it is as it was, and one heard again is new.
- The details are in [`docs/development/features.md`](../development/features.md), "Switches and access points set up by hand" and "Forgetting a device".
