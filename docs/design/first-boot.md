# First boot

What first boot does, from the captive portal to Activate, as settled by [Prototype: the first-boot journey](https://github.com/aquamoth/wrenway/issues/8). These rules are for the implementation and its tests. How the pages behave in general (action bars, bottom sheets, fields, colour, motion) is in [`interaction.md`](interaction.md).

## Starting point for the implementation

The prototype's UI is the starting point for the real web UI. It is a React, Vite and Tailwind app with mock data and no backend:

- branch `prototype/first-boot-journey`, folder `prototypes/daily-phone-ui/src/firstboot/`;
- the commit that closed the prototype: `04b10db`.

It covers the phone layout only. The laptop layout has not been reviewed, and laptop changes must not alter the agreed phone view.

The prototype had a bar of world controls for testing every scenario in seconds. The real web UI needs the same against simulated hardware: [Grilling: a hardware simulator for developing the web UI](https://github.com/aquamoth/wrenway/issues/25).

## The journey

1. **Doorway** (plain HTTP, from the captive portal): warns that the next page needs a certificate warning accepted, then moves to `https://router.local`. Arriving on HTTPS directly skips it.
2. **Check**: internet first, then firmware.
   - No cable: ask for the internet cable in a free port. Cable but no internet: say so. Deeper analysis (PPPoE and the like) waits for a later release.
   - Firmware is only checked with internet. The installed version shows green when current or updated, orange when an update exists, and red when the update fixes a security issue. Release notes are a small link under the label.
   - With an update, the primary button is "Update to x.y.z", with "Not now" under it. Updating downloads, installs to the other slot, restarts (ADR 0001), and the page carries on by itself.
3. **Admin password** (the root account): a suggestion shown by default and edited in place, with a show/hide icon button in the field, and "New password" and "Copy" under it. A real `new-password` field with a hidden `root` username, so password managers save the right thing. A QR code at laptop width only, hidden with the password.
4. **Scan the network**: Scan, or Skip. Lists only switches and access points; each row opens a bottom sheet. The scan can run again, from here and from the device list.
5. **Wi-Fi**: only when there is Wi-Fi to configure (see Rules). A display name and a password, both suggested and edited in place. No radio details: channels and encryption belong to each radio's own page later. "Keep Wi-Fi disabled" is offered, except to a device on the setup Wi-Fi, which would cut itself off.
6. **Devices**: everything that asked for an address or was found by a scan. All are Untrusted except the device doing setup, which is in Home. Each can be renamed and moved to Home, Visitors, Untrusted or the Black hole.
7. **Ready**, then **Activate**, a one-time button. It needs only the admin password. Internet is not required; a router may run in a lab without it.

**Until Activate**, DHCP serves every device but nothing is routed: every device is in effect black-holed, and what it tries to reach is logged.

**The AI path**: once the check page has internet, a computer (not a phone, not a device on the setup Wi-Fi) is also offered "Set up with an AI agent". Choosing it adds an agent step after the admin password, where Claude Code or Codex on that computer is linked; the wizard then stays on screen while the agent works. See [`ai-link.md`](ai-link.md), settled by [Prototype: linking an AI agent](https://github.com/aquamoth/wrenway/issues/9). (This replaces the earlier decision to offer AI only after Activate.)

## Rules

- **The Wi-Fi page appears** when the box has radios of its own, or when the scan adopted or trusted an access point. Once it has appeared, it stays in the wizard.
- **Scan before Wi-Fi**: the scan is what gives a plain box Wi-Fi at all. Adopting an access point reads its current Wi-Fi name and password before replacing its other settings, and the Wi-Fi page offers to keep them, so nothing has to join again. A new name or password is pushed to every adopted access point.
- **Access points set up by hand** (trusted, not adopted) can't be changed by the router. The Wi-Fi page asks the owner to set the same name and password on them by hand.
- **Units**: an adoptable unit is adopted after a confirmation ("Replace its settings"), one at a time. Any other unit gets hand-setup steps, a check by the router, then Trust, which makes it Reported. Any unit that isn't adopted can go to the Black hole. Every unit can be named in its bottom sheet.
- **Rescans** reach through units adopted since the last scan, so devices behind them (a printer behind a newly adopted switch) show up.
- **The setup Wi-Fi rename**: a phone set up over the setup Wi-Fi drops off when the Wi-Fi takes the household name. The claim follows the browser session: when the phone rejoins and opens `router.local` with its session cookie, setup carries on and the phone keeps its place in Home.
- **One device drives setup at a time.** A second device can take over. Before the admin password exists, it just takes over; after, it signs in with the password. The first device loses its session but stays in Home. The wizard starts again on the new device with everything already saved.
- **Home** is a placeholder name for the first access group, which has management access. Untrusted, not Home, is where new devices land.

## Scenarios to test

Hardware setups:

- **Plain box**: two ports, an unmanaged switch, two access points on stock firmware (found by the scan, set up by hand), and devices with fixed addresses that only a scan finds.
- **Box with Wi-Fi**: radios of its own and four ports, an unmanaged switch, no other Wi-Fi; set up over a cable or over the setup Wi-Fi.
- **Managed gear**: the box's Wi-Fi off, a managed PoE switch, three adoptable access points, a second switch the router can only report, and a printer that only shows up through the PoE switch once it is adopted.

World facts and events, in any combination with the above:

- WAN: works, cable but no internet, no cable; and plugging the cable in during setup.
- Firmware: current, newer, newer with a security fix.
- The phone rejoining after the Wi-Fi rename.
- A second device opening setup, before and after the admin password exists.

## Not prototyped, to implement and test

- **Set up over the setup Wi-Fi with nothing on the LAN side**: there is nothing to scan, so the scan step is left out. Test: a box with radios, the owner on the setup Wi-Fi, no link on any LAN port → the wizard has no scan step.
- The first device's page after a takeover: "Setup moved to another device".
- What the hand-setup checks verify depends on what each platform adapter can read from a unit.
- Firmware release metadata: GitHub releases carry no severity field. A signed manifest per release (version, severity, image hashes) is the likely carrier.
