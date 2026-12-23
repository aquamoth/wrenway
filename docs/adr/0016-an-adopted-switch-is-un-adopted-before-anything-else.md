# An adopted switch is un-adopted before the owner does anything else with it

**Status: accepted** ([#364](https://github.com/aquamoth/wrenway/issues/364)), 2026-12-23.

Once the router has adopted a switch or an access point, it is in control of it: it signs in with a password of its own, keeps its ports to the plan ([ADR 0012](0012-an-adopted-switch-follows-the-plan.md)) and puts back what is changed by hand. Its sheet still offered its hand-setup steps, Untrust and the Black hole, none of which mean anything for a device in that state. The only way out of an adoption was a factory reset of the device, which the sheet never said.

**An adopted device has one action, Un-adopt, and gets every other one back once it is un-adopted.**

- **Un-adopting changes nothing on the device.** The router stops setting its ports, PoE and Wi-Fi and stops signing in to it. It leaves the settings and the admin password as they are, so nothing on the network drops, and the owner signs in with the password the sheet still shows.
- **It is intent** (`unadopted` in the item's intent, `adopted: false` in `PATCH /api/v1/infrastructure/{id}`), so it is a change in History like any other. It isn't risky: no port changes.
- **The password is never thrown away** (`State.adopted`, [ADR 0007](0007-the-router-keeps-each-adopted-switchs-password-and-certificate.md)), since nobody else has it. A rollback, a revert or a restore keeps the latest one.
- **Adopt again** takes it up as it is, with the password kept, and sets it to the plan again.
- **A factory reset** of an un-adopted device has it offered for adoption like any other, and adopting it ends the un-adoption.
- **The API still takes `trusted` and `black_hole` for an adopted device.** The sheet doesn't offer them. The API's caller, or a state from before, may still have an adopted device untrusted or in the Black hole, and its sheet then has the way out of that.

## Considered options

- **Factory reset the device from the router:** no driver has a captured way to do it, a device reset that way drops everything behind it, and the owner who wants to set it up by hand would have to begin from nothing.
- **Forget the password on un-adopting:** the device would be lost to everyone until a factory reset.
- **Keep Untrust and the Black hole on an adopted device, as ways out of it:** each means "not mine", while the router goes on holding its password. The owner had to guess what either did to the adoption.
