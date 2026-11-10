# First boot: what the prototype settled

Notes for the implementation and its tests, collected while grilling and running the prototype ("Prototype: the first-boot journey"). The prototype itself is throwaway; these rules are what it was for.

## The journey

1. **Doorway** (plain HTTP, from the captive portal): warns that the next page needs a certificate warning accepted, then moves to `https://router.local`. Arriving on HTTPS directly skips it.
2. **Check page**: internet first, then firmware.
   - No cable: ask for the internet cable in a free port. Cable but no internet: say so. Deeper analysis (PPPoE and the like) is fog for a later release.
   - Firmware is only checked with internet. The installed version shows green when current or updated, orange when an update exists, red when the update fixes a security issue. Release notes are a small link under the label.
   - The page's button is "Update to x.y.z", with "Not now" under it. Updating downloads, installs to the other slot, restarts, and the page carries on by itself.
3. **Admin password** (the root account): shown by default, edited in place, with a hide toggle in the field, a new random suggestion and copy under it. A real `new-password` field with a hidden `root` username, so password managers offer to save the right thing. QR code on laptop width only, hidden with the password.
4. **Scan the network**: Scan, or Skip. Lists only switches and access points; each opens its own drawer. Can run again, from here and from the device list.
5. **Wi-Fi**: only when there is Wi-Fi to configure (see below). A display name and a password, both suggested and edited in place. No radio details here: channels and encryption belong to each radio's own page later. "Keep Wi-Fi disabled" is the quiet alternative, except for a device on the setup Wi-Fi, which would cut itself off.
6. **Devices**: everything that asked for an address or was found by a scan. All Untrusted except the device doing setup, which is in Home. Each can be renamed and moved to Home, Visitors, Untrusted or the Black hole.
7. **Ready**, then **Activate**: needs only the admin password. Internet is not required; a router may run in a lab without it.

Until Activate, DHCP serves every device but nothing is routed: every device is effectively in the black hole, with what it tries to reach logged.

## Rules

- **Wi-Fi page appears** when the box has radios of its own, or when the scan adopted or trusted an access point. Once it has appeared it stays in the wizard.
- **Scan before Wi-Fi**: the scan is what gives a plain box Wi-Fi at all. Adopting an access point reads its current Wi-Fi name and password before replacing its other settings; the Wi-Fi page then offers to keep them, so nothing has to join again. A new name or password is pushed to every adopted access point.
- **Access points set up by hand** (trusted, not adopted) can't be changed by the router: the Wi-Fi page tells the owner to set the same name and password on them by hand.
- **Units**: adoptable ones are adopted after a confirmation ("Replace its settings"), one at a time. The rest get hand-setup steps, a check by the router, then Trust, which makes them Reported. Any unit not adopted can go to the Black hole. Every unit can be named in its drawer.
- **Rescans** reach through units adopted since the last scan, so devices behind them (a printer behind a newly adopted switch) show up.
- **Setup Wi-Fi rename**: a phone set up over the setup Wi-Fi drops off when the Wi-Fi takes the household name. The claim follows the browser session: when the phone rejoins and opens `router.local` with its session cookie, setup carries on and the phone keeps its place in Home.
- **One device drives setup at a time.** A second device can take over: before the admin password exists it just takes over; after, it logs in with the password. The first device loses its session but stays in Home. The wizard starts again on the new device with everything already saved.
- **Home** is a placeholder name for the first group, which holds management access. Untrusted, not Home, is where new devices land.

## Not prototyped, to implement and test

- **Set up over the setup Wi-Fi with nothing on the LAN side**: there is nothing to scan, so the scan page is left out. Test: box with radios, owner on the setup Wi-Fi, no link on any LAN port → wizard has no scan step.
- The first device's page after a takeover: "Setup moved to another device".
- What the hand-setup checks actually verify depends on what each platform adapter can read from a unit.
- Firmware release metadata: GitHub releases carry no severity; a signed manifest per release (version, severity, image hashes) is the likely carrier. Belongs to a firmware-update ticket.

## Interaction patterns (standing)

- Declutter: values are edited in place; no edit-mode buttons; nothing repeats what a button already says.
- Wizard: one primary button at the bottom drives it, with at most one quiet alternative under it. Back on every page but the first; Forward only to pages already seen.
- Drawers: no close ✕. The grab handle, a tap outside or Esc puts them away; edits apply as made. Quiet actions that change something without finishing sit above; the primary at the very bottom finishes and puts the drawer away.
- Transitions: drawers slide over a fading backdrop; wizard pages slide in from the side they come from; reduced motion turns them off.
