# First boot

What first boot does, from the captive portal to Activate, as settled by [Prototype: the first-boot journey](https://github.com/aquamoth/wrenway/issues/8) and [Grilling: first-boot claim and lockdown rules](https://github.com/aquamoth/wrenway/issues/10). These rules are for the implementation and its tests. How the pages behave in general (action bars, bottom sheets, fields, colour, motion) is in [`interaction.md`](interaction.md).

## Starting point for the implementation

The prototype's UI is the starting point for the real web UI. It is a React, Vite and Tailwind app with mock data and no backend:

- branch `prototype/first-boot-journey`, folder `prototypes/daily-phone-ui/src/firstboot/`;
- the commit that closed the prototype: `04b10db`.

It covers the phone layout only. The laptop layout has not been reviewed, and laptop changes must not alter the agreed phone view.

The prototype had a bar of world controls for testing every scenario in seconds. The real web UI is tested against the hardware simulator instead, driven by an agent or from its command line, which gains each case below as its test is written ([`testing.md`](testing.md)).

## The journey

1. **Doorway** (plain HTTP, from the captive portal, which redirects every other site's address here: see The doorway and the captive portal): "Set up your router" warns that the next page needs a certificate warning accepted, then Continue moves to `https://router.local`. Arriving on HTTPS directly skips it. From Activate on, the doorway is the way in to manage the router (someone who types `http://router.local`): "Open your router", with "If your browser warns about the router's certificate, accept it to continue." and Open, to `https://router.local`. It changes at Activate, not at the password, because setup runs until Activate and another device may still take it over with a browser that has never seen the certificate.
2. **Check**: internet first, then firmware.
   - No cable: ask for the internet cable in a free port. Cable but no internet: say so. Deeper analysis (PPPoE and the like) waits for a later release.
   - The WAN row names the link it uses, such as "Port 2". Its address and upstream gateway show only when the owner asks for them: tapping the row opens its bottom sheet, which also draws the box's ports, where a tap sets the WAN port by hand (see The WAN). The owner is never asked which port to use.
   - Each other port where another router hands out addresses is named under the WAN row: "Another router is handing out addresses on this port".
   - Firmware is only checked with internet. The installed version shows green when current or updated, orange when an update exists, and red when the update fixes a security issue. Release notes are a small link under the label. Until signed release metadata exists (map 4), the row shows only the installed version, in a neutral colour, with no update status and no button, the same with internet and without ([#42](https://github.com/aquamoth/wrenway/issues/42)).
   - With an update, the primary button is "Update to x.y.z", with "Not now" under it. Updating downloads, installs to the other slot, restarts (ADR 0001), and the page carries on by itself.
3. **Admin password** (the root account): a suggestion shown by default and edited in place, with a show/hide icon button in the field, and "New password" and "Copy" under it. As soon as the owner types, pastes or clears, the password is their own and masks, with the QR code, so nobody reads it over their shoulder; if they press show after that, their choice stands from then on. "New password" brings back a fresh suggestion, shown again. A real `new-password` field with a hidden `root` username, so password managers save the right thing. A QR code at laptop width only, hidden with the password. Saving it signs this browser in and gives this device internet (see Rules). On a computer with internet, "Set up with an AI agent" is a leave-action under Next (see The AI path).
4. **Scan the network**: Scan, or Skip. Lists only switches and access points; each row opens a bottom sheet. The scan can run again, from here and from the device list. The core reads every address of the LAN over SNMP and tells switches and access points apart by what they say of themselves; anything else that answers, such as a printer with a fixed address, joins the devices ([#48](https://github.com/aquamoth/wrenway/issues/48); how: "The scan, infrastructure and jobs" in [`development.md`](../development.md)). A switch or access point that also asked for an address is listed only here, never among the devices. Its sheet ([#49](https://github.com/aquamoth/wrenway/issues/49)) names it in place and gives the hand-setup steps: give it a fixed address or leave it on DHCP, turn on SNMP v2c, read-only, with the community `public`, then check it. The check passes when the router reads it over SNMP; then Trust makes it Reported. Move to the Black hole puts it in the Black hole, through its access group, and Take it out of the Black hole puts it back in Untrusted.
5. **Wi-Fi**: only when there is Wi-Fi to configure (see Rules), between the scan and the devices. A display name and a password, both suggested and edited in place. No radio details: channels and encryption belong to each radio's own page later. "Keep Wi-Fi disabled" is offered for the box's own radios, except to a device on the setup Wi-Fi, which would cut itself off. In the first build ([#50](https://github.com/aquamoth/wrenway/issues/50)) the only Wi-Fi is access points set up by hand: the first one trusted (and not in the Black hole) brings the household's Wi-Fi in, with a name and a password the core suggests once and saves, so every device shows the same; the page asks the owner to set the same on each such access point by hand, offers "New name", "New password" and "Copy", and no "Keep Wi-Fi disabled", since the router can't turn off an access point it doesn't configure (the Black hole takes one off the network). How: "The household's Wi-Fi" in [`development.md`](../development.md).
6. **Devices**: everything that asked for an address or was found by a scan. All are Untrusted except the device doing setup, which is in Home. Each can be renamed and moved to Home, Visitors, Untrusted or the Black hole, but for the device the owner is using, which stays where it is (the lockout rules in [`rest-api.md`](rest-api.md): it would be cut off from Activate on).
7. **Ready**, then **Activate**, a one-time button. It needs only the admin password. Internet is not required; a router may run in a lab without it.

**Until Activate**, DHCP serves every device but nothing is routed: every device, switches and access points included, is in the setup group, which is captive, reaches the appliance's setup and nothing else, and logs what it drops. The one exception is the device driving setup, once the admin password is saved (see Rules).

**The AI path**: on the admin password page, a computer with internet (not a phone) is also offered "Set up with an AI agent", a leave-action under Next. A computer on the setup Wi-Fi gets it too. Choosing it saves the password and goes to an agent step, where Claude Code or Codex on that computer is linked; the wizard then stays on screen while the agent works. "Continue without an agent" goes on to the scan. See [`ai-link.md`](ai-link.md), settled by [Prototype: linking an AI agent](https://github.com/aquamoth/wrenway/issues/9). The offer sits on the password page, not the check page, because linking needs the password ([Grilling: first-boot claim and lockdown rules](https://github.com/aquamoth/wrenway/issues/10)).

## Rules

- **The Wi-Fi page appears** when the box has radios of its own, or when the scan adopted or trusted an access point. Once it has appeared, it stays in the wizard.
- **Scan before Wi-Fi**: the scan is what gives a plain box Wi-Fi at all. Adopting an access point reads its current Wi-Fi name and password before replacing its other settings, and the Wi-Fi page offers to keep them, so nothing has to join again. A new name or password is pushed to every adopted access point.
- **Access points set up by hand** (trusted, not adopted) can't be changed by the router. The Wi-Fi page asks the owner to set the same name and password on them by hand.
- **Units**: an adoptable unit is adopted after a confirmation ("Replace its settings"), one at a time. Adopting needs the unit's adoption plugin, which the router downloads when the scan finds the unit; without internet, nothing is adoptable, and every unit is set up by hand or skipped, then adopted once the router is online ([Grilling: the plugin architecture](https://github.com/aquamoth/wrenway/issues/31)). Any other unit gets hand-setup steps, a check by the router, then Trust, which makes it Reported. Any unit that isn't adopted can go to the Black hole. Every unit can be named in its bottom sheet.
- **Rescans** reach through units adopted since the last scan, so devices behind them (a printer behind a newly adopted switch) show up.
- **The setup Wi-Fi rename**: a phone set up over the setup Wi-Fi drops off when the Wi-Fi takes the household name. The claim follows the browser session: when the phone rejoins and opens `router.local` with its session cookie, setup carries on and the phone keeps its place in Home.
- **One device drives setup at a time.** A second device can take over. Before the admin password exists, it just takes over; after, it signs in with the password. The first device loses its session and its internet, and goes back to Untrusted; the owner can move it to Home again on the Devices step. It is told within seconds over the live channel (WebSockets): "Setup moved to another device". The wizard starts again on the new device with everything already saved.
  - The device that drives setup before the password exists is the first to open setup while nobody drives it ([#47](https://github.com/aquamoth/wrenway/issues/47)). A second device that opens setup sees "Setup is running on another device", naming the device that drives it, and takes over with one button; once the password exists it signs in on the sign-in page first. The first device's "Setup moved to another device" offers to take setup back, with the password once it exists, since that device was signed out.
  - A takeover ends the sessions started on the first device only; other signed-in browsers, and a linked agent, stay signed in. The wizard starts again at the check, and Forward goes as far as it had gone.
- **Home** is a placeholder name for the first access group, which has management access. Untrusted, not Home, is where new devices land.

### Claim and lockdown

Settled by [Grilling: first-boot claim and lockdown rules](https://github.com/aquamoth/wrenway/issues/10).

- **No proof of physical presence.** Anyone who can reach the box can take setup over until the admin password exists. A cable is physical already, and the first release's central box has its Wi-Fi off. If a stranger sets the password first, the owner can't sign in and does a factory reset. The takeover notice on the first device is what makes the owner notice.
- **The setup Wi-Fi** is Enhanced Open (OWE) in transition mode: encrypted, not closed.
- **No timeout** on the passwordless state, on any port or on the setup Wi-Fi.
- **Internet before Activate** goes to the device driving setup only, from the moment the admin password is saved. It follows the claim: after a takeover it moves to the new device, and after the setup Wi-Fi rename it follows the session cookie to the phone's new address. Every other device stays black-holed until Activate. The device driving setup is the last one to take it (see One device drives setup at a time), which saving the password from a device does too; until Activate it has Home's access (the internet and the management) whichever access group it has been moved to on the Devices step (from another browser: it can't move itself), and from Activate on it is routed as its group says. A password saved from no device the appliance can tell gives nobody internet. Firmware checks and updates on the check page are the router's own traffic, not the device's.
- **A linked agent** is not a device that drives setup. It acts for the root account through its grant, and a takeover leaves it linked.
- **A reboot before Activate** keeps everything saved: the password, the certificate, sessions, adopted units, names and group choices, agent grants and the wizard's place. The wizard resumes where it was, and nothing is routed. The WAN check runs again.

### The WAN

Settled by [Grilling: our router behind another of our routers](https://github.com/aquamoth/wrenway/issues/34).

- **Picked automatically only until Activate.** Every port listens for an upstream DHCP server at the same time, so no port waits for another to time out. Any port with a lease is a WAN candidate, with or without internet.
  - The first lease that reaches the internet makes its port the WAN at once, without waiting for the other ports. A late modem just turns the check green.
  - With leases but no internet, the first port that got a lease becomes the WAN. The router may sit behind another router that isn't online yet, and nobody is asked about it.
  - Until Activate the WAN may move, for example when the owner moves the modem cable. Detecting the move may take a power cycle.
- **Set by hand**: the owner can make any port the WAN, even one with no lease yet. Before Activate it is done from the WAN row on the check page. After Activate it is done in the owner's configuration UI, as a risky change that reverts unless confirmed within 90 seconds ([`rest-api.md`](rest-api.md)). The WAN uses DHCPv4 only in the first version.
- **Fixed after Activate.** The WAN never moves by itself, so a travel router plugged into a LAN port can't become the WAN.
- **Another port with a foreign DHCP server**, such as an old router left on the LAN side, gets no DHCP from us. The check says "Another router is handing out addresses on this port".
- **No lease on any port**: Activate is still allowed, with no WAN.
- **The internet check** resolves DNS and opens HTTPS to the host of the release manifest, which the firmware check contacts anyway. Nothing else is probed.

### Factory reset

- **With the password**: from the web UI.
- **Without the password**: a red **Factory reset** button appears under the password field on the normal sign-in page at `router.local`, only while all of these hold:
  - the box booted less than 10 minutes ago;
  - the device asking is on a wired port;
  - 60 seconds of listening on every port and radio found nothing else: no other address, no LLDP or other switch traffic, no Wi-Fi client, no upstream DHCP server.

  It leads to a page that explains the danger carefully; continuing there resets the router. An unmanaged switch with only that device behind it can't be detected, and that is accepted: someone who can unplug everything and power-cycle the box could reinstall it anyway.
- **What it wipes**: see Factory reset in `CONTEXT.md`. The new certificate means linked CLIs must link again. Adopted switches and access points keep what the router pushed to them until the next scan adopts them again.
- **How to get there in a disaster** (unplug everything, power-cycle, connect one computer by cable) is described in the documentation only, never in the web UI.
- A boot-menu entry is not planned, but not ruled out.
- **An owner who still knows the password but lost the only trusted device** can't reach the sign-in page today, since every new device lands in Untrusted. The proposal is a recovery sign-in with the factory reset's proof of presence ([Regain access: a forgotten password, or the only trusted device lost](https://github.com/aquamoth/wrenway/issues/64)).

### The doorway and the captive portal

- **The rule**: plain HTTP on port 80 serves the doorway to a request for one of the appliance's own names: `router.local`, `router.home.arpa`, its LAN address, and `localhost` and the loopback addresses (the names its certificate covers, plus the LAN address). Any path and method gets the same page. A request for any other host gets `302 Found` with `Location: http://router.local/`, `Cache-Control: no-store` and a tiny body that links there; the browser follows it to the doorway. A request that names no host (HTTP/1.0) gets the page. The rule is the same before and after Activate. Before Activate the HAL redirects a captive device's plain HTTP to any address to port 80, so every web address it opens is redirected. From Activate on no group is captive, so only the appliance's own names arrive, and they get the page as before.
- **Why a redirect**: each system sends a probe over plain HTTP when it joins a network, and reports a captive portal ("sign in to this network") when the answer isn't the one it expects. A redirect is the answer every one of them reads as a portal, and its `Location` tells the system what to open:
  - **Windows** (NCSI) fetches `http://www.msftconnecttest.com/connecttest.txt` and expects `200` with "Microsoft Connect Test" in the body. Microsoft documents a non-200 status such as 302, or a 200 with other content, as a hotspot ([NCSI overview](https://learn.microsoft.com/en-us/windows-server/networking/ncsi/ncsi-overview), [NCSI FAQ](https://learn.microsoft.com/en-us/windows-server/networking/ncsi/ncsi-frequently-asked-questions), [Troubleshoot NCSI](https://learn.microsoft.com/en-us/troubleshoot/windows-server/networking/troubleshoot-ncsi-guidance)), and asks portals to keep redirecting every request until the device is let through ([Captive portals](https://learn.microsoft.com/en-us/windows-hardware/drivers/mobilebroadband/captive-portals)). Yet on the box, a Windows 11 laptop that got the doorway with `200` showed only "no internet", never the sign-in prompt; so the doorway answers other hosts with a redirect.
  - **Android** fetches `http://connectivitycheck.gstatic.com/generate_204` and expects `204`. Any other 2xx or 3xx is a portal, and a redirect's `Location` is the page its login screen opens ([CaptivePortalProbeResult](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/common/captiveportal/src/android/net/captiveportal/CaptivePortalProbeResult.java), [NetworkMonitor](https://android.googlesource.com/platform/packages/modules/NetworkStack/+/refs/heads/main/src/com/android/server/connectivity/NetworkMonitor.java), [Android 11 captive portal](https://developer.android.com/about/versions/11/features/captive-portal)).
  - **Apple's systems** probe `captive.apple.com` over HTTP when they join a network, to detect the interception ([Apple's hosts](https://support.apple.com/en-us/101555), [Apple developer news, 2020](https://developer.apple.com/news/?id=q78sq5rv)). Apple publishes neither the path (`/hotspot-detect.html`) nor the expected body ("Success"); a redirect is never that body, so it reads as a portal.
  - **Firefox** fetches `http://firefox-portal-detection.com/generate_204` (older builds `detectportal.firefox.com`), and takes anything but the expected answer, a 3xx included, as a portal ([Firefox captive portal detection](https://firefox-source-docs.mozilla.org/networking/captive_portals.html)).
- **Why `router.local`, not the LAN address**: the doorway's button goes on to `https://router.local` anyway, since the certificate names no LAN address (the subnet may move), so a device that can't reach `router.local` can't get past the doorway either way. And `router.local` is reachable from boot: avahi-daemon answers it on the LAN bridge (the image's `/etc/avahi/avahi-daemon.conf`), and a system that asks unicast DNS for it instead gets the appliance from the captive view, which answers every name with it.
- **DNS needs nothing special**: Windows also looks up `dns.msftncsi.com`, which should be `131.107.255.255`. The captive view answers it with the appliance, like every name. From Windows 11 on the HTTP probe always runs, and the lookup only finds where to send it ([NCSI FAQ](https://learn.microsoft.com/en-us/windows-server/networking/ncsi/ncsi-frequently-asked-questions)), so the probe reaches the doorway and its redirect decides.
- **The standards' way**, for later: [RFC 8952](https://www.rfc-editor.org/rfc/rfc8952.html) (the captive portal architecture) says solutions must not need forged DNS or HTTP answers, which only work in browsers. Its way is [RFC 8910](https://www.rfc-editor.org/rfc/rfc8910.html), a DHCP option (114) or RA option naming the URL of the [RFC 8908](https://www.rfc-editor.org/rfc/rfc8908.html) API, which tells a device it is captive and where to go. Android 11 and later and Apple's systems since iOS 14 and macOS 11 read it. The API must be served over HTTPS with a certificate the device trusts, which the appliance's self-signed one isn't, so the doorway keeps to plain-HTTP interception for now.
- **Tests**: the rule is the core's (`crates/core/src/web/doorway.rs`, its web tests in `crates/core/tests/web/doorway.rs`, and `web/e2e/doorway.spec.ts`, where a probe's address is redirected to `router.local` and lands on the doorway). The behaviour suite checks the HAL's part, that a captive device's plain HTTP to any address reaches port 80, with a stand-in for the core.

## Scenarios to test

Hardware setups:

- **Plain box**: two ports, an unmanaged switch, two access points on stock firmware (found by the scan, set up by hand), and devices with fixed addresses that only a scan finds.
- **Box with Wi-Fi**: radios of its own and four ports, an unmanaged switch, no other Wi-Fi; set up over a cable or over the setup Wi-Fi.
- **Managed gear**: the box's Wi-Fi off, a managed PoE switch, three adoptable access points, a second switch the router can only report, and a printer that only shows up through the PoE switch once it is adopted.

World facts and events, in any combination with the above:

- WAN: works, cable but no internet, no cable; a lease from another router with no internet (that port becomes the WAN); leases on several ports, where the first to reach the internet wins without waiting for the slower ones; setting the WAN by hand before Activate, and after it with and without confirming; plugging the cable in during setup; a modem that comes up minutes later; moving the cable to another port before Activate; an old router serving DHCP on a LAN port; a DHCP server appearing on a LAN port after Activate (the WAN stays put).
- Firmware: current, newer, newer with a security fix.
- The phone rejoining after the Wi-Fi rename.
- A second device opening setup, before and after the admin password exists: the first device is told within seconds, loses internet and lands in Untrusted.
- Internet before Activate: none for any device before the password is saved; then only the device driving setup.
- A reboot or power cut at each step: the wizard resumes with everything saved.
- Factory reset without the password: the button shows only within 10 minutes of boot, on a wired port, after 60 quiet seconds; it doesn't show with a second device, a switch, a Wi-Fi client or an upstream server present.

## Not prototyped, to implement and test

- **Set up over the setup Wi-Fi with nothing on the LAN side**: there is nothing to scan, so the scan step is left out. Test: a box with radios, the owner on the setup Wi-Fi, no link on any LAN port → the wizard has no scan step.
- **The AI offer** is still on the check page in the prototype; it moves to the admin password page.
- The factory reset button on the sign-in page, and the page that explains the danger.
- The live channel (WebSockets) that tells the web UI about linked agents and the agent's progress. (Takeovers are built: [#47](https://github.com/aquamoth/wrenway/issues/47).)
- What the hand-setup check verifies is what the appliance can read from the switch or access point, not the HAL: the router reads it over SNMP at its address, the way the scan does, and it must answer as the same switch or access point (its hardware address) ([#48](https://github.com/aquamoth/wrenway/issues/48), built in [#49](https://github.com/aquamoth/wrenway/issues/49)). Checking its settings themselves (no DHCP server, bridge mode) waits for what real hardware answers; LLDP waits for real hardware too.
- Firmware release metadata: GitHub releases carry no severity field. A signed manifest per release (version, severity, image hashes) is the likely carrier.
