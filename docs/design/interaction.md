# Interaction design

How the web UI behaves, so the same decision is made once and applied everywhere. It covers the phone layout, which is the one reviewed so far; laptop layout must not change anything here without a decision recorded in this file.

Domain words (access group, Untrusted, adopted, Reported…) come from `CONTEXT.md`. This file defines the UI words. The rules came out of [Prototype: the first-boot journey](https://github.com/aquamoth/wrenway/issues/8); what first boot itself does is in [`first-boot.md`](first-boot.md).

## Vocabulary

**Page**: one full screen with a title, its content and an action bar.

**Wizard**: a fixed sequence of pages, such as first boot. Each page is a **step**.

**Action bar**: the strip pinned to the bottom of a page or bottom sheet that holds its buttons. The tabs of the daily view have none: an action there is a row that opens its sheet, whose action bar holds its buttons (the Settings tab, #128).

**Primary button**: the one filled button on a screen, for the action recommended right now. _Avoid_: CTA (marketing term), default button (in desktop dialogs that means the button Enter triggers).

**Text button**: a button drawn as coloured text with no fill, for every action that isn't the primary. _Avoid_: quiet button, silent button, link (a link goes to another document).

**Icon button**: a button that is only an icon, with an accessible label, such as the show-password eye.

**Bottom sheet**: a panel that slides up from the bottom over a dimmed **backdrop**, for one item's details and actions. _Avoid_: drawer (in Material Design a drawer is side navigation), modal, popup.

**Drag handle**: the short bar at the top of a bottom sheet. Tapping it or dragging it down dismisses the sheet.

**Row**: one entry in a list: icon, name, a status line or pill, and a chevron when it opens something.

**Chevron**: the `›` at the end of a row, meaning "opens this item".

**Status line**: one short line of text under a row's name that states its current state, such as "Adopted".

**Pill**: a small rounded label for a category the item belongs to, such as its access group.

**Inline field**: a value shown inside a borderless input, edited where it stands, with no separate edit mode.

**Danger zone**: a card outlined red that holds an action which can't be undone and loses the owner's data, such as the factory reset, with a warning that says what is lost, shown before anything is tapped.

**Confirmation dialog**: a card in the middle of the screen, over a dimmed backdrop, that asks once more before an action takes away what the owner set up, such as Forget (#178). Its title is the question, naming the item ("Forget tablet?"); under it, a short text on what happens next; then the action, filled red, and Cancel under it. It opens over the page or sheet the action is on, which keeps its buttons where they are. _Avoid_: popup, alert, modal.

## Principles

1. **Declutter.** Before adding a button, pill, card or line, check whether an existing control can carry it. Nothing repeats what a button already says. No row is shown for something with nothing to act on, unless its state is what the list is for (the Network tab, which says what is reachable).
2. **State lives in the control.** A control shows its own state (a version in red, a button that says what it needs). No added status line appears or disappears and moves the layout.
3. **Plain words.** Labels are verbs that name the result ("Trust", "Update to 0.9.1", "Replace its settings"). "Next" only when the action is just moving on. No "OK", no "Submit".

## Actions

Every action has two separate properties, and each decides one thing:

- **Emphasis** decides the style. The action recommended now is the primary button; everything else is a text button. At most one primary per screen.
- **Effect** decides the position. An action either **stays** (it acts on what is on screen: check, adopt, trust, move to the Black hole) or **leaves** (it moves to another page or dismisses the sheet: Next, Skip, Done).

**Order in the action bar**: actions that stay sit above actions that leave. Within each group, the primary comes first. The way out is therefore always at the bottom, and a staying action is never mistaken for one that moves on.

| Screen | Top | Bottom | Why |
| --- | --- | --- | --- |
| Your network, Devices | | **Next** (leaves, primary) | Nothing to start: what the router hears shows up by itself (#168) |
| Firmware available | **Update to 0.9.1** (stays, primary) | Not now (leaves) | The update runs on this page |
| Wi-Fi | **Next** (leaves, primary) | Keep Wi-Fi disabled (leaves), only for the box's own radios | Both leave; primary first |
| Switch or access point, set up by hand | **Trust** (or Open settings, while it is trusted by cable) and Check settings side by side (stay), then Move to the Black hole and, while it is trusted, Untrust (stays) | | Trust first, then the hand setup, then the check that confirms it (#170). The pair never moves, and each shows its state in itself: Trust is the primary until it turns into a greyed "Trusted ✓" (greyed "Trust Office switch first" behind a switch nobody trusted yet); Check settings is greyed until it is trusted, then the primary, spins while it runs, and says "Settings OK ✓" (outlined green) or "Check again · no answer" (outlined orange). The sheet stays open throughout, dismissed by its handle. Untrust (#208) takes it back to not trusted yet, with Trust in the pair, so the action bar has no Trust of its own, and Untrust holds its place there, unseen, so the pair doesn't move; it is risky (its port loses its trunk), so it reverts unless confirmed. It has no Forget |
| Switch or access point, in the Black hole | Take it out of the Black hole (stays) | **Done** (leaves, primary) | Nothing more to do |
| Wi-Fi's sheet, with a change typed | **Change Wi-Fi** (stays, primary), Cancel (stays) | | The 90-second reconnect warning stays visible above the buttons (#162, #215) |
| Switch or access point, confirm adopt | Cancel (stays) | **Replace its settings** (leaves, primary) | Same |
| Device: Forget (#163) | Forget this device (stays), last of the staying actions | | Asks in a confirmation dialog over the sheet (#178): "Forget tablet?", what happens next, a red **Forget** (dismisses the sheet, then forgets it) and Cancel. The sheet's buttons stay as they are. On the device in use it is ruled out |
| Settings, Restart's sheet | **Restart now** (stays, primary) | Cancel (leaves) | Once the router answered, the sheet says "Restarting…" with a spinner and can't be dismissed; the banner covers the gap, and once the router answers again the page loads the Home tab afresh |
| Settings, Factory reset's sheet | **Erase and shut down** (stays, primary, red) | Cancel (leaves) | It waits for the password to be checked; once accepted the page shows only the factory reset |
| Settings, Download configuration's sheet | **Download** (stays, primary) | Cancel (leaves) | It asks for the admin password, which the file is locked with; once saved the sheet closes |
| Settings, Restore a configuration's sheet | **Restore** (stays, primary) | Cancel (leaves) | It asks for the file and the admin password (and the file's own only when the admin password doesn't open it); a wrong password outlines its field red and says so as a refusal ("Incorrect admin password.", "Incorrect file password."); a file from another box says so in the sheet, and the button then says "Restore anyway"; once accepted it says "Restoring…" with a spinner while the page waits for the router, and after 15 seconds without an answer one line appears under the fields: "If this page doesn't continue, unplug this device's network cable and plug it back in." (on the recovery's restore page, to a device on the router's own Wi-Fi: "If this page doesn't continue, turn this device's Wi-Fi off and on.") |
| Welcome, at first boot | Restore a saved configuration (stays) | **Set up** (leaves, primary) | Restoring asks for the file and its password in place, and the bar turns into **Restore** and Cancel |
| Welcome, on the install stick | **Install on this box** (stays, primary), Try it first, Run from live USB with a saved configuration (stays) | | Install confirms in place in a danger zone card, and the bar turns into a red **Erase and install** and Cancel; the saved configuration asks for the file and its password in place, and the bar turns into **Restore** and Cancel. With no disk to install on, Try it first is the primary. Try it first moves on, but sits where the page's lines name it: the three are the page's choices, in the owner's order (#125) |
| Settings, Install on this box's sheet | **Erase and install** (stays, primary, red) | Cancel (leaves) | It names the disk, or lists them to pick one, and asks for the admin password |

**A disabled primary button says what it needs** in its own label ("Activate · needs a password").

**Confirm in place.** An action that overwrites something outside the router (adopting replaces a unit's settings), or cuts off every device of a kind (a new Wi-Fi name or password, #162), turns into an explicit second step in the same action bar ("Replace its settings" with Cancel). No dialog boxes, but one: an action that takes away what the owner set up for an item, such as Forget, asks in a **confirmation dialog** (#178), since a second step in the same bar didn't read as a question. Cancel, a tap on its backdrop and Esc leave everything as it was. The Settings tab is the exception: each of its actions opens a bottom sheet with the action and Cancel, since a step in its page could scroll out of sight (#128).

## Wizard navigation

- Back sits top left on every step but the first.
- Forward sits top right only when the owner has already been on the next step.
- Progress shows as one short bar per step at the top.
- Going forward, the new page slides in from the right; going back, from the left. The action bar stays put.

## Bottom sheets

- No close ✕. The drag handle, a tap on the backdrop or Esc dismisses the sheet.
- Edits apply as they are made, so dismissing never loses anything and there is no Save.
- A sheet for an item that doesn't exist yet, such as a new schedule, has nothing to save to: it keeps its fields until its primary action makes the item ("Create", which says what it still needs while it can't be used), and closes once the item is made. Dismissing it drops the item.
- The head is the item's icon and its name as an inline field, or plain text when the name can't be changed (a built-in group whose name is fixed).
- A sheet opened from another, such as a device from its group's sheet, slides up over it; dismissing it shows the one under it again. Esc dismisses only the top one, and while a confirmation dialog is over it, Esc is the dialog's Cancel.
- The action bar follows the rules above. A leaving action takes effect once the sheet has slid away, so its content never changes during the slide.

## Banner

**Banner**: a slim strip across the very top of the screen that warns about something the appliance is doing to every client at once, or that this page has lost it (below). While a confirm window is open, every signed-in page says when the risky change reverts unless confirmed, and which change, cut short to one line ("Reverts at 21:31:30 unless confirmed: Rolled back to revision 3"). A change made meanwhile joins the window and restarts its 90 seconds, and the banner follows: it says how many changes revert together, at the new time, and names them oldest first, so the one that opened the window leads ("2 changes revert at 21:32:40 unless confirmed: Rolled back to revision 3, Renamed device …").

- It lies over the page and over an open sheet's backdrop, and takes no room: nothing under it moves when it comes or goes. Every page's heading starts below it, so it covers no control.
- While the window is open it has nothing to tap, and taps go through it. Every signed-in page confirms the change by itself once a new connection of its own gets through: any device that still reaches the management proves the appliance can still be managed, which is all the window guards. So the warning only flashes while some page gets through, and stays while none does.
- It is orange (needs attention), and stays, on every page, until the window closes, confirmed or reverted, however many changes join it. A revert shows in the history, and as the **revert notice** (below).
- Once the window closes confirmed, the banner says so, in the same place, for about 5 seconds: green "Confirmed: Rolled back to revision 3". Then it fades out (instantly gone with reduced motion). Screen readers hear it as a status. A window that reverted gives way to the revert notice instead.
- That outcome is a **lingering note**: whoever reads it keeps it (WCAG 2.2.1 Timing Adjustable, as Material's snackbar and Carbon's toast do). Its time stops while the pointer is over it or it has keyboard focus, and runs on once neither is so, with at least a moment left. A tap dismisses it at once.

The banner also says when the page has lost the appliance, as while it restarts: once the page's live connection has been down for about 2 seconds (a shorter blip shows nothing), "Can't reach the router · reconnecting…" with a spinner where the other notes have their sign, in dark gray (gray is for what the page can't tell; dark, so it stands out from the page's own pale gray), with nothing to tap, until the connection is back. While it is down, the page tries again at once when it shows again or the browser has a network again, as after a phone has joined another Wi-Fi (#301). Screen readers hear it as a status. Meanwhile every control that sends a request is grayed out (see **Requests**).

- It shows on first boot's pages too (the wizard, and the page that offers to take setup over), not only in the daily view: a pulled cable matters there as much. It fits above the wizard's row of Back and the progress bars, so it covers nothing there either. The sign-in page follows nothing live, and has no such banner.
- After Activate from a device on the router's own Wi-Fi, while Activate's window is open, the whole screen says what to do next, from Activate on until the page reaches the router again after losing it: "Join Copper Den", the household Wi-Fi's password with Copy password (a web page can't join a Wi-Fi nor open the phone's Wi-Fi settings, so the phone pastes it), "Then come back to this page" and "1:12 left", the time left before the box reverts ([#301](https://github.com/aquamoth/wrenway/issues/301), see A box with one port in [`first-boot.md`](first-boot.md)).
- A link that dies without closing the connection, as when a cable is pulled or the appliance hangs, goes silent: the appliance sends a heartbeat every 2 seconds, and a page that has heard nothing for 5 seconds takes it as lost, shows the banner at once (it has missed the appliance for longer than 2 seconds by then), and connects again.
- While it lasts it wins over the confirm window's banner: what the page last heard of the window may be stale, and the page can't confirm anything meanwhile anyway.
- Once the connection is back, the page hears the window as it is now and shows its banner again, or how it ended. Otherwise the banner says green "Connected again" for about 3 seconds, a lingering note.
- Once the connection has been down for about 30 seconds, the page may never get it back by itself: after a reset or a reinstall the appliance has a new certificate, which the page's new connections fail on, silently to the page. The banner then says "Can't reach the router" with **Reload**, a text button at its end, the one thing on it that takes a tap; reloading shows the browser's certificate warning, which explains it. The page goes on trying meanwhile, and if it gets through the banner says "Connected again" as before.

**A device on the old network** ([#321](https://github.com/aquamoth/wrenway/issues/321)): a device still at an address another DHCP server handed out, once the router serves its own range again, says "On the old network: unplug it and plug it in again." in orange in its row's status line, in every list and the Devices step's, and in an orange card under its sheet's head; the map's mark says it short. It goes once the device has an address from the router. See "The WAN" in [`first-boot.md`](first-boot.md).

**The old network** ([#320](https://github.com/aquamoth/wrenway/issues/320)): a page that came to the router at the address it keeps on another DHCP server's network, once that server is silenced, says so at the top of every page, sign-in included: orange, "You're on the old network. Reconnect to get a new address. This one stops working in 5:42.", counting down each second (`1:05:42` from an hour up). It sits in the page's flow, not over it, so it covers nothing and wraps on a narrow screen, and stays at the top as the page scrolls; the strip that says the page has lost the router goes over it. Nothing on it takes a tap. See "The WAN" in [`first-boot.md`](first-boot.md).

## Refusal

**Refusal**: when the appliance refuses a change a control made at once (a pause button, a group's choice on a device's sheet, a sheet's action that leaves, such as Roll back), the page shows the refusal's message as the appliance wrote it, such as "\"tablet\" is the device you are using: pausing it would cut you off, so you can't pause it.". It is a strip near the top of the screen, under the confirm window's banner, and takes no room: nothing under it moves when it comes or goes. Sheets rise from the bottom, so it sits over a sheet's backdrop, never over a sheet's Done or its choices, and a tap on it only dismisses it, never what is under it. It is red-tinted (it says no), there is one per page, it is a lingering note (see **Banner**) that fades out after 6 seconds, and the next refusal, from whichever control, takes its place. The control keeps the state the appliance has; a group's choice that was refused is outlined red as well, until the next tap on a choice. A control whose change has a place of its own for words, such as a sheet's primary button ("Create · …"), keeps them there instead.

**Ruled out, not refused**: a change the page can tell the appliance would refuse is never offered. Its control is grayed out and does nothing, and its tooltip (and accessible description) gives the reason in the appliance's words. So it is with the lockout rules: on the device the page is on, the group choices that would cut it off, its pause button, and its access group's pause button. So it is with Roll back on a revision the router is already set up as ("Nothing would change: the router is already set up as at this revision."); on a phone, which has no hover, its sheet says the same in its text.

## Revert notice

**Revert notice**: when a change reverts because nobody confirmed it in time, every page says so in the notification bar, where refusals show, above any refusal: "Reverted: Rolled back to revision 3. It wasn't confirmed within 90 seconds.", with **OK** at its end ([#131](https://github.com/aquamoth/wrenway/issues/131), the owner's call, after the owner took a reverted router for the restored one). It names every change in the window, oldest first, as the banner does.

- It is solid red with white words: it is an alert the owner must see, not a refusal that goes by. It never fades and needs no hover; it stays until someone taps OK.
- The appliance keeps it, so it shows on every page that follows the appliance live: one that watched the revert happen, and one that loads or reconnects afterwards, after a restart of the core too. Pages that follow nothing live, such as the sign-in page, show it once signed in.
- Any revert counts: a risky change, a rollback, and a restore on a router with History ("Reverted: Restored a configuration. …"), at its deadline or because the core started again before anyone confirmed it. A newer revert takes its place. A restore on a router without History is kept at once, so it never reverts ([#132](https://github.com/aquamoth/wrenway/issues/132)).
- **Before the router can say it**, a page that has lost the router says what it expects: when the deadline of a window it heard passes while it can't reach the router, it shows at once, in the same place, "Not confirmed within 90 seconds. The router reverts the change." ([#132](https://github.com/aquamoth/wrenway/issues/132), the owner's call). It is orange, not red: it is the page's expectation, not what the router said (see **Colour**). It has no OK, and stays until the page reaches the router again: then the router's red notice takes its place, or, should another page have confirmed the change after all, it simply goes. The router can't tell the page its deadline then, so the page counts the window's 90 seconds from when it heard it, by its own clock: a page that loaded while the window was open expects the revert late, never early.
- OK clears it for the router: every page drops it, and a reload doesn't bring it back. Once the admin password exists only a signed-in page can, and before that any page that reaches the setup. OK is a request like any other (see **Requests**).

## Requests

Most controls send a request to the appliance: a button that acts, a choice, a field that saves as you type. Three rules keep them plain when the link is bad, as when a cable is pulled:

- **Not while the router can't be reached.** While the banner says "Can't reach the router", every control that sends a request is grayed out and does nothing, with "Can't reach the router" as its tooltip and accessible description, as a ruled-out control has its reason; an inline field is read-only. So nothing waits in the browser to act once the link is back. What sends nothing still works: reading the page, opening a sheet, changing tabs, Done, Cancel, Copy. A page with no banner, such as the sign-in page, never grays out.
- **Every request has a time limit** of 8 seconds, its answer included; one that carries or fetches a configuration file (a restore, an install that brings one, a download) has 60 seconds, since the router opens the file and may restart its LAN ports before it answers. A request not answered by then is abandoned, and the refusal strip says "Couldn't reach the router. Try again.", also for a control that keeps refusals in a place of its own, such as a field outlined red: the words are not about its value. The control stays as it was. An answer that comes later is never heard, so the page never moves on or changes half a minute after a tap. The request may still reach the appliance once the link is back, but too late: every write says by when it must arrive, by the appliance's own clock, and the appliance refuses one that comes later, doing nothing (docs/design/rest-api.md, Transport). So a request the page gave up never changes the router.
- **A tapped control shows that its request is pending**, inside itself, until it is answered or has failed: a spinner after a button's label (in place of a pause button's icon, of a port's number, and beside Back and Forward), and `aria-busy`. Nothing moves. Meanwhile it takes no other tap, and neither do the other controls of its group that send, such as its action bar's. A label that already says what is going on ("Checking…") says that instead. Fields, chips and day buttons, whose state follows the appliance live, show none.

The wizard follows the same rules: every move (Next, Back, Forward) is saved with the appliance first, so it is a request, as Activate and Take over setup are.

## Fields

- Values are inline fields: a borderless input inside a white card that outlines blue while focused.
- The field gets the full width; actions about it sit on a line under it: generate on the left, copy on the right.
- Generated values (passwords, Wi-Fi names) are shown by default. A password field has a show/hide icon button inside it, because only Edge offers one of its own; Edge's own toggle is hidden so there is never two.
- The admin password is a real `new-password` field with a hidden `root` username, so password managers offer to save it. Other secrets, such as the Wi-Fi password, are marked for password managers to ignore.

## Lists

- A row that can be acted on has a chevron and opens a bottom sheet for that item.
- State goes in the status line ("Ready to adopt", "Adopted", "Reported", "Black hole"); membership goes in a pill (the access group).
- Where a list's one state is whether each row is reachable, a dot at the row's end carries it instead: green reachable, red not, grey while the page can't tell. A row that opens nothing has no chevron. The Network tab's map (below) puts the same dot before the name of the Internet and of each hub but an inferred switch.

## Colour

- Green: fine, current, done. Orange: needs attention. Red: severe, act soon. Severity is carried by the colour of the existing value, such as the installed firmware version, never by an extra badge.
- Blue: actions. Filled blue for the primary button, blue text for text buttons. Filled green only for the final Activate. Filled red only for the last step of what erases the router: the factory reset's "Erase and shut down" and an install's "Erase and install"; and a confirmation dialog's action, such as Forget. A restore's "Restore" is blue: it is a change in History like any other, which reverts unless confirmed (#126). Red text only for the buttons in the danger zone (Install on this box, Restore a configuration, Factory reset) and the recovery's Factory reset.
- A **refusal** is tinted red: pale, with dark red words, since it says no.
- The **revert notice** is solid red, with white words and a white OK: an alert that stays until dismissed, never a button that erases.
- The page's own **expected revert** ("Not confirmed within 90 seconds. …") is orange (Tailwind's amber, as the confirm window's banner): it needs attention, but it is what the page expects, not what the router said, so it is never red.
- The one exception is the **pause button** of an access group or a device, as on `prototype/daily-phone-ui` (variant A): filled green while access runs and red while it is paused. Its colour is its state, its label names what a tap does (Pause, Resume), and it keeps its size whichever it says. It is neither a primary nor a text button, so several can share a screen, one on each group's card.

## Sharing

- **Sharing Wi-Fi.** Open **Home → Wi-Fi** to share or change the household Wi-Fi. A visitor can scan the QR code or read the saved name and password. The copy icon in the password field turns into a check mark after copying.
- **Changing Wi-Fi** (#162, #215). Each field has an **Edit** button that selects its contents. Owners can also type directly in a field. **New password** suggests a replacement. While either value differs from what is saved, the action bar offers **Change Wi-Fi** and Cancel. A warning above the buttons explains how to reconnect over Wi-Fi or an extender, when a wired device can stay connected and when the change reverts. Dismissing the sheet discards edits. A refused value gets a red outline and the button explains what it needs. The QR code always uses the saved details.

## Motion and focus

- Bottom sheets slide up in about 0.3 s and down in 0.2 s; only the backdrop fades. Pages slide about 48 px with a fade, in about 0.3 s. Overlay pages fade in, and so does a confirmation dialog, in about 0.15 s; it takes the focus as it opens.
- When the device asks for reduced motion, every transition is cut to an instant.
- Focus rings show only for keyboard focus (`:focus-visible`), as a blue ring. A button blurs after a tap, so no ring lingers on a button that stays on screen.

## Network map

**Network map**: the Network tab's drawing of the network, a star of hubs with a fisheye focus ([Prototype the network map as a star of hubs](https://github.com/aquamoth/wrenway/issues/161), built in [#169](https://github.com/aquamoth/wrenway/issues/169)); it replaced the wiring scheme of #146. _Avoid_: scheme, topology, graph.

- **Hubs and spokes.** The router and each switch, access point and inferred switch is a round **hub**, with what hangs off it fanned round it on straight lines, in port order, so they read as the ports on its front: the router's all the way round, its biggest spoke along the screen's longer side (down on a phone, sideways on a laptop), the Internet one spoke among them, on the port it is on, with no WAN tile; any other hub's in 280°, away from what it hangs off. A hub's devices sit on a ring as small as their names allow, and the line between two hubs is as long as both need.
- **Interfaces.** A numbered circle sits on a hub's rim for each port in use, facing what it leads to, nudged apart where two would collide. A free port has none: it leads nowhere. An item with one port (an access point) shows no number. Where the router can't tell a link's port, its line ends on the rim, facing it, with no circle (#160).
- **Port colours have one job, the link's state**: green in use, orange with an anomaly (dark is free, on a sheet's port panel). There is no blue: the lines show the way to the internet.
- **Lines** are solid and straight; their thickness is the speed the cable runs at, 100 Mbit/s thin to 10 Gbit/s thickest. The Internet's is blue, a Wi-Fi line light blue with the device's (or an extender's) **signal** on it (four bars: from −55 dBm up four, from −65 three, from −75 two, else one; green at three or four, amber at two, red at one; and the dBm, #155), a slow cable's orange with its speed. A **badge** sits on a free stretch of its line, from the item at its end outwards, never touching an icon, a disc, a name or a group mark; where the line has no such stretch, it is left out.
- **The focus**: the selected hub sits at full size in the centre; what is further out is drawn closer in and smaller (`s / (1 + s⁴)^¼`, flat near the centre), so the whole network always fits. Names and group marks go once an item is too small to read. A tap on a hub selects it and slides it into the centre; dragging moves the map with the finger and, on letting go, the hub nearest the centre is selected. A pinch, or Ctrl and the wheel, zooms in fine steps scaled by the wheel's own movement; the wheel pans, sideways with Shift or a trackpad's sideways swipe. A tap on the selected hub opens its sheet; a tap on a device opens the device's. Nothing folds away: there is no +/−.
- **Labels.** A device is its icon, with its name in semibold and its access group under it as a quiet mark (its icon and name, small and grey, not a pill), faded while it is offline. A device still on the old network says so after its group, the words orange: "Home · on the old network" ([#321](https://github.com/aquamoth/wrenway/issues/321), see The old network). A hub's name is bold, under its interfaces, with the reachable dot before it. An inferred switch, which nobody has seen, is a hollow ring with a fork in it, named by how many devices are behind it ("2 devices") in grey italics, with no dot; its sheet has its full name.
- **Hub pictures.** The router is always the Wrenway logotype, a white W on its purple. A switch is a box of ports under two arrows going opposite ways (to be rethought: at fisheye size it reads as a dark disc with dots). An access point is radio waves. A known model gets its own colours. A hub's own anomaly is an orange outline round its disc.
- **Unknown connections.** A dashed line with a question mark means the router has yet to locate the cable. The map uses it for a switch or access point with no known link and for a wired device whose connection the router cannot place. The status dot still shows whether the item is reachable.
- **No scan** (#168 took back #164's Scan button): a switch or an access point plugged in shows up by itself once the router hears it. One that nobody trusted yet hangs off the router with no port, Untrusted as a quiet mark under its name; a tap selects it and opens its sheet, with Trust, the hand-setup steps and Check settings (#170). A device with a fixed address that the router hears joins the devices in Untrusted.
- **The Black hole stays on the map** (#166): a switch or an access point in it hangs where an untrusted one does, off the router with no port, Black hole under its name, and a tap selects it and opens its sheet, which takes it out again. Nothing ever becomes unreachable but by Forget.
- **Online things never disappear; an offline untrusted thing is hidden** (#166): a device in Untrusted, or a switch or an access point nobody trusted, is not shown while it is offline: not on the map, the Devices tab, Home's counts and Untrusted card, the Family tab's counts, a group's sheet, or first boot's Devices step and its switches and access points step. It is hidden, not dropped: the appliance still lists it, a sheet open on it stays, and it shows again, as it was, once it is online. So a switch or an access point that is gone goes away once the owner untrusts it (#208): there is no Forget for one. An offline device in any other group, the Black hole's included, and an offline trusted switch stay, faded or with a red dot.
- **Filters** live behind the **funnel**, a round button right of the heading (#171): it opens a sheet with **Online** or **All**, one of two, and an on/off switch per access group, which hides that group's devices while it is off. A group's switch hides a switch or an access point in it that the router doesn't read too: the Black hole's one in it, Untrusted's one nobody trusted yet (#166). A trusted switch or access point always stays. The map draws online devices only at first; while the filters are anything else, a blue dot on the funnel says so. There is no line saying what is filtered.
- **A hub's sheet starts with its disc** (#176): beside its name, the sheet of the router, a switch, an access point or an inferred switch shows the disc the map draws, without its interfaces: the logotype, the switch's ports, the radio waves, a known model's own colours, the hollow ring with its fork, and the orange outline of its own anomaly. One nobody trusted yet is greyed, its colour taken away and faded, and gets its colour back once trusted. A device's sheet keeps its icon.
- **A hub's sheet shows its port panel** (#172): the front of the router, or of a switch or an access point with more than one port for a cable, with every port, coloured as on the map (dark free, green in use, orange with an anomaly), the Internet's with a globe in place of its number, more than eight in two rows with the odd ports on top. A known model has its own colours, the router a purple box; the hub's own anomaly outlines the panel orange. It sits right under the hub's name, so a cable followed to it shows the port it arrives on. A tap selects a port, ringed blue, and one line under the panel says what is on it: "Port 9 · Storage · 100 Mbit/s", "Port 3 · Free", "Port 2 · Internet", "Port 16 · Router, port 4 · 2.5 Gbit/s", with an anomaly's reason under it in orange. The panel opens on the port of its link toward the router (the router's on the Internet), so the line is always there and nothing moves. It replaces the rows of its links; Model stays under Details.
- **An inferred switch's sheet lists its links**, one row per port: the other end, and under it where the link came from ("From LLDP", "From a forwarding table", "Heard on the router's own port") and its speed. Links are only what the router worked out (#160): there is nothing to confirm or change, and a port the router doesn't know isn't named.
- **A single port reads like a device** (#173): a switch or an access point with one cable port at most (an access point's radio is no port) has no links in its sheet. Its details start with **Connected to**, the item and port its cable leads to ("Office switch, port 1"), the item's name a link that follows the cable; then **Speed**, **State** (Online or Offline) and **Model**, above its address. A switch or an access point no link reaches has no Connected to.
- **Following** (#172, #173): a name that is a link in a sheet opened from the map moves the map's focus to what it names, a device too, and the sheet switches to that item's. The names that follow a cable are what is at the other end of a hub's selected port, the item in a "Connected to" row (a device's, or a single-port switch's or access point's) and at the other end of a link row; a hub's panel then opens on the port the cable arrives on. Opened anywhere else, there is no map to follow a cable on, and those names are plain; a Wi-Fi client's row opens its sheet over it instead.
- **An access point's Wi-Fi clients** (#173): under a small "Wi-Fi clients" heading, every access point's sheet lists the devices online on its Wi-Fi, by name: each with its icon, its name, its access group as a quiet mark, and its signal (bars and dBm) where the access point tells it. One gone offline isn't listed: it may be gone for good, or turn up on another access point at any second. A tap on a row follows to the device. While none is online the heading isn't there either.
- **A Wi-Fi extender** (#174): an access point that joined another's Wi-Fi instead of a cable is an access-point hub like any other, the same picture, hanging off that access point on a solid light-blue Wi-Fi line with its signal badge, with no interface circle or port number at either end. Its sheet says "Connected to Living room AP, over Wi-Fi" (the name follows to it), then its Signal, State and Model, and its own Wi-Fi clients. The access point's Wi-Fi clients list it first, with "Extender" in place of a group, and a tap follows to it. Its hand-setup steps begin "Extender mode: join the network's Wi-Fi as its uplink", carrying the VLANs over it, in place of a trunk port.
- **Anomalies** (#151): where the network doesn't carry out the router's plan, what it is on is drawn orange, needing attention: the hub's outline, the port's interface, and the line that leaves that port. No badge or line is added. The item's sheet has a card for each, outlined orange, under the item's own card: why and what would fix it. A limitation the household may live with has one button, an outlined pill (not a primary: a sheet may hold several), that names what accepting it keeps (#159): "Keep apart by address only" for a switch that can't put devices on their group's VLAN, "Leave them on one port" for several devices sharing a port; it closes it, and the card and the orange go. A fault (a slow cable, a port set up otherwise than its steps) has no button: it clears itself once the router no longer sees it. An item's sheet also shows the one on the port it hangs off, its own cable's; a device's sheet the one on the port it is alone on, above its details. Accepted ones are not shown again. A switch shows that it can't put devices on their group's VLAN only once a device connects on it without it asking the router's RADIUS server, never the moment it is trusted, so the owner can set it up by its steps first.
- **A slow cable** (#152), one running slower than both its ends can, is an anomaly on its port, and the one place a badge is added: its speed on its line, short ("100M", "1G"), as an orange pill, on a free stretch of the line as a signal sits. It goes when the cable runs as fast as both ends can. Why reads "Port 9 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.", the fix "Try another cable, or another port."
- **Hand-setup steps** (#151, #158, #170): the steps, numbered: SNMP, its ports by role, then the router as RADIUS server with the secret shown as it is and the copy icon (two overlapping squares, as the Wi-Fi password has), then RADIUS Disconnect, and last its management address on the Infrastructure VLAN (left on DHCP, recommended, or a fixed address in its subnet, #179). Trust comes first, then these steps, then the check that confirms them: until a check has passed since it was trusted, the item's own sheet lists them all, its ports by the rule the roles follow until it is trusted and read, then port by role; once a check has passed, its sheet has a row, "Hand-setup steps", which opens them in a sheet of their own.
- It fills the screen under the heading, from edge to edge of the window, on a phone and on a laptop; nothing else on the tab scrolls.
- **First boot's Your network step draws the same map** ([#321](https://github.com/aquamoth/wrenway/issues/321)), devices included, online only, with no funnel and no anomaly; a tap on any hub opens its sheet, a trusted one gets a green tick, and a device's sheet is the Devices step's. See step 5 in [`first-boot.md`](first-boot.md).

## Out of scope for now

- Laptop layout: not reviewed. A laptop change that alters the phone view needs a decision here first.
- Gestures beyond taps (swipe between steps, drag a sheet down) are expected later.
