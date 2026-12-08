# Adoption confirms itself, and the router keeps the credentials

The appliance can adopt a factory-fresh switch: set it up itself rather than leave it to the owner by hand ([#205](https://github.com/aquamoth/wrenway/issues/205)). A GS1900 is the first model. Three decisions shape it.

**Each model is a driver behind two traits, in the core.** `adoption::Driver` reads a switch with `public` for adoption: its firmware, and whether it is at its factory settings. `adoption::Session` runs one adoption step by step. Each step reads back what it set before it returns, and nothing saves until `save` is called. The engine runs the order, and knows nothing of SNMP OIDs or web forms. A device profile names a model's driver (`profiles::Driver`) and the firmware versions adoption was tested on. Another model is one more profile entry and one more driver. The drivers live in the core, as features start there (AGENTS.md). One can move into an adoption plugin later, behind the same traits.

**Adoption confirms itself instead of joining the confirm window.** A GS1900 has no confirm timer of its own. Every change applies to its running configuration at once, and a restart or a power cycle brings back the last saved one. So, until the switch saves, the way back is always there. The engine has the switch save only once the router has proved what the confirm window would: it hears the switch answer on the Infrastructure VLAN, through the router's own trunk, with the router's SNMP community. Then it saves at once, and the owner sees "Adopted ✓". A step that fails stops the adoption, saves nothing, and has the switch restart: over SNMP while `public` can still write, through its web UI with the new admin password after that. If it can't be reached, the owner is told to power-cycle it.

**The router keeps the admin password it picks.** It is random (16 characters, letters and digits), kept in the state (`State.adopted`, by hardware address) as the RADIUS secret and the SNMP community are, and never logged. A rollback, a revert and a restore keep it (`adoption::kept_from`), since the switch keeps it whatever the router's revisions say. It is the way into the switch's own settings page: masked on the switch's sheet, shown by an eye or copied without showing, and handed out by its own request only then, never in the switch's status, so no page holds it until the owner asks (#156). The factory password is tried only after the owner presses Adopt, never while the router reads switches to find them.

## Considered options

- **Adoption as a revision in the confirm window:** the window is the router's revisions, reverted by putting an earlier state back. That undoes nothing on a switch, and the window doesn't exist before Activate, when most switches are adopted. Reverting would need the switch's own way back anyway. Waiting 90 seconds for a client to confirm also proves less than the router reaching the switch on its new VLAN.
- **The owner confirms after the switch answers:** one more press, which proves nothing the router can't read itself. The owner might also be away from the sheet while the switch's unsaved settings wait to be confirmed.
- **Save after each step:** a failure halfway would leave a saved, half-adopted switch that only a factory reset brings back.
- **A configuration restore (upload a whole config file):** sets VLANs and ports in one go. But it costs a reboot each time, can't remove `public` (its absence means the default), and can't move the management VLAN reliably (research branch `research/gs1900-adoption`).
- **Drivers as plugins now:** no plugin system exists yet, and one model doesn't justify building one.

## Consequences

- One adoption runs at a time (409 `adopting`). It is a job (`kind` `adopt`, with `item` and `step`), followed on the `jobs` topic like an install.
- A switch is offered only when it is trusted, reached by cable, of a model with a driver, on a tested firmware, and at its factory settings. Any other shows why not, and its hand-setup steps stay. A switch set up already needs a factory reset first. The appliance never overwrites a configuration someone made.
- The router writes to a factory switch while finding it, but only once and only harmlessly: its `sysLocation`, as it is, to prove that `public` can write. It does this only for a switch that shows every other factory sign.
- The web UI is reached over HTTPS where the switch serves it, the first certificate pinned for the adoption, since a switch's certificate is self-signed. Where it serves no HTTPS, plain HTTP is used and the log warns. The GS1900's login obfuscation hides nothing there.
- What only a bench run can prove is listed in [`docs/development/features.md`](../development/features.md), "Adoption": the forced password change's form, the restart form, and how long a switch takes to get its lease on the Infrastructure VLAN.
