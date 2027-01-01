# Wrenway

A management system for a home router appliance, built for households with one technical owner and family members who only ever use a phone. These are the words used across the map, tickets and specs; use them and avoid the listed synonyms.

## People

**Owner**:
The person who sets up and runs the appliance for a household, and the role that may reconfigure everything: create and delete access groups, and set up the network itself. Technical enough to drive an AI coding agent, not necessarily a network engineer. The root account is the first owner; there can be more.
_Avoid_: admin, superadmin, IT person, power user

**Household member**:
A person who uses the appliance's daily features from a phone without configuring the network. Typically holds the manager role.
_Avoid_: end user, parent, family member (as a role)

**Account**:
Someone who signs in to the appliance, holding a role (owner or manager). People who never sign in, such as children, have no account; the access groups their devices are in stand for them.
_Avoid_: user, person, profile

**Root account**:
The first account, created at first boot, with every right. The owner holds it.
_Avoid_: admin account, superuser

**Manager**:
The role that runs what an owner has set up, on every access group: pauses groups and devices, uses overrides, creates, edits and deletes schedules, deactivates and activates them, promotes devices out of Untrusted, moves devices between existing access groups (the black hole included), and renames devices and access groups. It cannot create or delete access groups, or change how the network is set up.
_Avoid_: admin, parent

## Devices and groups

**Device**:
A phone, computer, TV or other thing of the household's that uses the network, as opposed to the infrastructure it connects through. The appliance knows a device by the hardware addresses it has used and, later, by its own Wi-Fi key. A new address counts as the same device only on proof: the owner saying so (Same machine as…), the session that drove setup signed in from it while Activate's confirm window is open, and later the device's own Wi-Fi key; never its name alone. Otherwise it is a new device: in Home before Activate, in Untrusted from Activate on. The access group belongs to the machine, so every hardware address of a device gets its group. When the owner says two devices are one machine, the one the appliance knew first keeps its name, group, icon and settings, and the other's go; saying an address is not this machine makes it a device of its own again, with nothing set for it. Both are changes like any other, so a rollback undoes them.
_Avoid_: client, host, station, endpoint

**Access group**:
A named set of devices that share the same network rules: which other groups they may connect to, whether they may reach the internet and the appliance's management (its **Connections**), internet schedules, filtering and speed. Every known device belongs to exactly one access group. Each has a group subnet of its own and, behind a reported or adopted switch or access point, a group VLAN. Four are built in (Home, Visitors, Untrusted and the Black hole); the owner creates others, each with a name no other group has and an id the appliance never gives again, and deletes them. A new one's devices reach each other and the internet, with no throttle, no **download limit** and no **upload limit** (the most each of a group's devices may receive from the internet, and send to it, which the owner may set for every group but Untrusted and the Black hole), and Home may connect to them; anything else waits until the owner allows it. Deleting one moves its devices to a group the owner picks (Untrusted unless changed) in the same change, and its schedules lose it; a schedule left with no group goes with it.
_Avoid_: zone, profile, network (as a synonym)

**Untrusted**:
The access group a device lands in when the appliance doesn't recognise it, from Activate on (before Activate a new device lands in Home). A state for observing a device, not banning it: it keeps a throttled internet connection, may connect to no other group nor to the appliance's management unless the owner allows it (but to the management while Activate's confirm window is open, so a phone back under another hardware address can confirm it), and its DNS lookups are logged. The router passes nothing between two devices in it. It is built in: it can't be deleted or renamed, but it can be opened, paused and scheduled, and a device can be moved back into it. The web UI shows a device there only while it is online: offline, it is hidden, not forgotten, and shows again as it was once it is back. A switch or an access point not trusted yet (one reached over Wi-Fi the owner hasn't trusted, or one the owner untrusted) is in no access group, but its own traffic gets Untrusted's rules (isolated, throttled, logged), while the traffic of the devices behind it passes as through an unmanaged switch, each device in its own group.
_Avoid_: guest, quarantine, blocked, "untrusted switch" for a switch in this group (a switch is never in an access group: say a switch not trusted yet)

**Forget**:
What the owner does to a device the household no longer has: everything set for it goes, and the appliance lists it nowhere. Should it be heard again, at any of its hardware addresses, each is a new one, in Untrusted (in Home before Activate). It is a change like any other, so a rollback to before it brings it back as it was, whether or not it was heard again since. A switch or an access point isn't forgotten: the owner untrusts it, and one untrusted that is offline is hidden.
_Avoid_: delete, remove (the thing itself is still out there; the appliance just no longer knows it)

**Connections**:
Which access groups may connect to which, and to the internet and the router (**Management access**), as the owner allows it: a grid with a column for each group that connects and a row for what it may connect to. A check works one way: the group in the column may open connections to the one in the row, and is answered, but not the other way around. It also finds the devices there, such as a printer, which a group without the check doesn't. A group's own devices always may to each other, as far as the group lets them. Home may connect to everything from the start, every other group to the internet alone. The Black hole is not in it.
_Avoid_: firewall rules, matrix, allow list

**Management access**:
The access-group rule that lets a group's devices reach the appliance's management (the web UI, the API, the MCP server). The web UI's Connections call it Router. The first device attached at install lands in a group that has it, and one group always does: the last to have it can't lose it. Untrusted has it while Activate's confirm window is open, and otherwise only if the owner allows it.
_Avoid_: admin network, role (a role belongs to a person)

**Visitors**:
The access group for guests' devices: good internet speed, and no connection to the home's other groups or to the appliance's management unless the owner allows it. The router passes nothing between two of them, but two on the same switch or access point may still reach each other there. A deliberate placement, not a trusted device. It is built in, like Untrusted: it can't be deleted or renamed.
_Avoid_: guest (ambiguous with Untrusted)

**Black hole**:
The access group for devices that must stay off the network for good, such as a visitor who should not come back. A device there seems to be online, but all of its traffic is logged and silently discarded, with no feedback of any kind. On the box's own Wi-Fi it is dropped at the radio, both ways, and taken off that Wi-Fi. It takes effect at Activate: until then a device placed there is in the setup group, like every other. Moving a switch or an access point there is a risky change. One there cuts off everything that comes through it, since the appliance can't trust it to pass traffic: alone on one of the box's ports, that port carries nothing; behind a trusted switch, the appliance drops everything heard on that switch's port to it, and the owner disables that port by hand; behind a switch not trusted yet, it drops what it places behind it, as best it can. It stays where it was on the map, its branch greyed, until it or anything behind it is heard or read somewhere else, where it moves: it is in one place on the map, ever. The devices behind it keep their own access groups, back in them once it leaves the Black hole or they turn up on another port. Devices on the same switch behind it still reach each other there, since that traffic never reaches the appliance.
_Avoid_: blacklist, ban, blocked

**Setup group**:
The access group every device is in before the owner activates the appliance, whatever group the owner has placed it in, and every switch and access point but a trusted one, which is in the Infrastructure network from the start. The one exception among devices is the device driving setup: once the admin password is saved it is in Home, with the internet. Every device found before Activate is placed in Home, served from Home's subnet, and stays there at Activate, with neither a move nor a new address, unless the owner placed it elsewhere: one placed in Visitors, Untrusted or the Black hole moves at Activate. The setup group is captive, has management access, reaches no other device and has no internet, and its dropped traffic is logged. It is built in, nobody can move a device into it, and it exists only until Activate.
_Avoid_: setup network, onboarding group

**Recovery group**:
The access group the HAL is handed, from Activate on, for the one device a recovery admits while its own group wouldn't let it reach the appliance's management: it reaches the management and nothing else, no internet and no other device. It is built in, nobody can move a device into it, and it exists only while the recovery lasts.
_Avoid_: rescue group, admin group

**Default group**:
The access group whose rules the HAL applies to a hardware address the appliance hasn't placed yet, such as a new device whose lease the core hasn't heard: the setup group before Activate, Untrusted after. So a new device's first DHCP request and first captive-portal probe never fall into a gap.
_Avoid_: fallback group, catch-all

**Newcomer**:
A hardware address the appliance hasn't placed in an access group or the Infrastructure network yet: a new device until the core hears its lease, or a switch or an access point not trusted yet. It gets the default group's rules, and its address before Activate from the LAN subnet, which is Home's, and from Activate on from Untrusted's subnet, from its very first DHCP request, so it never shares Home's subnet unless it is placed in Home ([#206](https://github.com/aquamoth/wrenway/issues/206)). While a door is open, that address is from the subnet of the group it is open to. The one device a recovery admits isn't one: it is on the LAN subnet while the recovery lasts.
_Avoid_: unknown device, stranger

**Promotion**:
Moving a device from Untrusted into another access group, done by a person from a phone.
_Avoid_: validation, approval

**Open door**:
The few minutes in which a new device goes straight into one access group instead of Untrusted, because someone who may move devices shows that group's code ([ADR 0023](docs/adr/0023-a-groups-code-opens-the-door-for-new-devices.md)). The code is the household's ordinary Wi-Fi code; what makes it the group's is that the door is open. It lets in only devices new to the appliance, which one the owner has forgotten is again, each as a change by whoever opened it, and it closes when the page that shows the code does, after five minutes at most. There is one at a time.
_Avoid_: group code or group password (the code has nothing of the group in it), pairing, invitation

**Icon**:
The picture a device or an access group shows wherever it appears, picked by a person from the icon pack bundled with the web UI (Tabler Icons), or an image of their own they uploaded, and kept by name in the item's spec. Without one, a device shows what it likely is, where it announces that, or the logo of its likely operating system, or the icon for any device when there is none, and a built-in group its own.
_Avoid_: avatar, logo, emoji

**Likely kind**:
What a device likely is, by the services it announces on the network: a TV, a speaker or a printer. Observed, never set, and never shown as fact: it only picks a device's default icon.
_Avoid_: type, category, device class

**Likely operating system**:
The appliance's best guess at the system a device runs, from what the device sent: its DHCP client's vendor class and the options it asked for, the name it gave for itself, and the browser someone signed in from on it. Observed, never set, and never shown as fact: it only picks a device's default icon.
_Avoid_: OS, platform, fingerprint (for the guess itself)

## Rules over time

**Schedule**:
Recurring blocks of time on one or more access groups, during which their internet access is off. The appliance's own management stays reachable, so a schedule never locks anyone out. A schedule can be deactivated, and then it stays off until someone activates it again.
_Avoid_: rule, timer

**Pause**:
Stopping all network access for one access group or one device, the appliance's management included, whatever its schedules say, until someone resumes it. The device stays in its access group; a pause is not the black hole. Nobody can pause, or move to another group, the device they are using.
_Avoid_: block, override

**Override**:
A temporary change to one schedule's effect that ends by itself and leaves the schedule untouched: skip its next block, delay a block by 30 minutes, or end the running block. It applies to every access group the schedule covers.
_Avoid_: rule change, editing the schedule

**Time online**:
How long an access group's devices had internet activity above a threshold, per day, week and month. Shown, never enforced.
_Avoid_: screen time, usage (usage is an amount of data, not of time)

**Traffic**:
What is sent and received as it goes by: the bytes the whole home, an access group or a device receives from and sends to the internet, or a port of the appliance's, a switch's or an access point's receives and sends to wherever its cable leads. Shown as a speed over time, up to now. Traffic between two devices at home never counts as a device's.
_Avoid_: bandwidth (what a link could carry), load

**Usage**:
How much the whole home, an access group or a device received from and sent to the internet in a day, a month or a year, added up, and what a usual week there is. Counted by the hour from the appliance's first start, and kept until a factory reset; what a device used in a group stays that group's when the device moves or is forgotten. Of the configuration files, only one with everything has it. Shown, never enforced.
_Avoid_: consumption, data plan, quota, statistics, time online (that is hours, not bytes)

**Site**:
What a device used on the internet, by the name people know it by: a well-known service (YouTube), whatever domains it delivers from, or else the domain itself (`example.com`). Every domain counts; no list decides which are followed. Adverts, what carried little and what has no name are together as Other.
_Avoid_: app, website, service (that is one kind of site), host, address

**Time per site**:
How long each device of an access group used each site, and how much it carried, by the day, week and month. Off until someone turns it on for the group. Only minutes and megabytes for each device, site and day are kept, for a year or until they are erased: never pages, searches or the time of day. Only the admin sees it. It is time on the network, not in front of a screen. Shown, never enforced.
_Avoid_: screen time, tracking, history, time online (that is for all sites together), usage (an amount of data, whatever the site)

**Family view**:
The page where a person sees access groups and their schedules, pauses groups, uses overrides and sees time online. Every access group with schedules appears the same way; nothing is tied to particular people.
_Avoid_: parent page, kids' page

## Network

**Infrastructure**:
The appliance and the household's switches and access points, which devices connect through. A switch or an access point is in no access group. It is trusted (Reported, in the Infrastructure network), not trusted yet (its own traffic gets Untrusted's rules), or in the Black hole, which wins over trust. One the appliance finds by cable during setup is trusted from that moment; one it finds from Activate on waits, with only what Untrusted has, until the owner trusts it (ADR 0026), and Home says so. The owner can untrust any one, reached by cable or not, and it stays untrusted until the owner trusts it again. One reached over Wi-Fi, an extender or anything behind one, is not trusted until the owner trusts it. The appliance can't tell an extender from a cabled item when it finds it (both are heard on the box's port), only once an access point lists it among its Wi-Fi clients, so every item counts as reached by cable until then, and once reached over Wi-Fi it stays so.
_Avoid_: network gear, equipment, unit, node (one item is simply a switch or an access point)

**Adopted**:
A switch or access point the appliance set up itself: its model has an adoption driver, and the owner chose **Adopt** for it while it was trusted, reached by cable and at its factory settings. The appliance runs the steps the device's driver declares — reading each back where the device supports it — sets a new admin password and moves its management onto the Infrastructure network, and confirms adoption only once the device answers there. Where supported, saving waits for that confirmation. A model whose firmware has a single management VLAN, such as the Zyxel NWA50AX PRO, is managed on the LAN untagged instead, where it is at its factory settings, and confirmed there: tagged, it would drop the household Wi-Fi's traffic coming back to it untagged, so its clients get no address. Its admin sign-in is protected by the password the appliance set, and such a model can't keep groups apart on Wi-Fi anyway. The GS108T v1 is managed on the LAN too: its firmware answers on the LAN untagged and on every VLAN of its uplink whatever its management VLAN, so moving that achieves nothing, and it stays reachable on every VLAN of its uplink; its admin sign-in is protected the same way. A failed adoption that changed the device can be **tried again**: the appliance signs in with the admin password it gave it, skips each step the device reads back as done, and goes on from where it failed; it stops, asking for a factory reset, where it can't tell whether a step was done and doing it again isn't safe. One found back at its factory settings is adopted from the start. The appliance keeps the admin password it picked (and the device's pinned identity key, where its channel uses one) and shows the password to the owner on request. One not at its factory settings needs a factory reset before it can be adopted. An adopted switch whose driver can **follows the plan** (ADR 0012): whenever the plan for it changes, the appliance sets its ports and VLANs to it, nearest the router first and never cutting its way to the router, and puts a port set by hand back once it reads it back or checks it; nothing joins or waits on the **Confirm window**. One that doesn't answer shows "Updating its ports…" until it does; one that answers and fails turns each port that differs into an anomaly saying what to do by hand. Its last known **Link** is kept across restarts, so an adopted unit unplugged keeps its port. On one whose driver sets PoE, the owner turns each port's PoE on or off, a change in History like any other, and the appliance keeps it so with its ports. One that refuses the admin password the appliance kept for it, as after a factory reset, or locks the appliance out for its wrong tries, which only the appliance's own tries can, or shows another identity key than the one pinned for it, as one replaced, reset or on other firmware does, is signed in to with that password no more, a restart of it no matter, and is offered for adoption again as if never adopted, as the model it is now, until the owner adopts it again; what the appliance kept for it stays until then. An adopted OpenWrt gets the packages the appliance reads its forwarding table and guards its bridge with, from OpenWrt's own feed, and gets them again whenever they are found missing (ADR 0015). An owner who wants to set it up by hand **un-adopts** it first (ADR 0016): the appliance sets nothing on it from then on and leaves it as it is, with the admin password it gave it, which it still shows; the owner can have it adopted again as it is, and one factory reset since is offered like any other. While it is adopted, the appliance is in control of it, so its sheet offers neither Untrust nor the Black hole. Later builds: the owner is told of a hand edit put back.
_Avoid_: managed (a managed switch is one that can do VLANs), taken over

**Reported**:
A switch or access point the appliance doesn't configure, which is trusted: found by cable during setup, or trusted by the owner ("this is mine") when found from Activate on or reached over Wi-Fi, so the appliance reads it and answers its RADIUS requests. Trust comes first; then the owner sets it up by hand, and the appliance's **check** of its settings confirms that setup by reading it, which it does only for one that is trusted. The appliance reads a trusted one with an SNMP community of its own, picked once as the RADIUS secret is, which the hand-setup steps ask for read-only; the check fails while it still answers `public`, or while that community can change its settings. It shows as reachable, with whatever status the appliance can read, and the owner configures it by hand. Its own traffic is in the Infrastructure network. When its configuration changes from what the appliance last checked, the owner is told; the appliance never acts on it.
Trust goes outward from the box, one hop at a time: one behind a switch or access point nobody trusted yet can be trusted only once that one is. The owner can **untrust** any one, reached by cable or not: it is not trusted yet again, its port loses its trunk, and it stays so, heard again or after a restart, until the owner trusts it again.
_Avoid_: unmanaged, unsupported

**Infrastructure network**:
The network of the trusted switches and access points, built in, with a subnet and a VLAN of its own, which the appliance picks as it picks a group subnet and a group VLAN (a VLAN no group has and no multiple of 10, 99 unless taken), and which nobody changes. A trusted switch or access point gets its address there by DHCP, by its hardware address, from the moment it is trusted, before Activate too: one found by cable during setup takes its address there as soon as it is found. Its management address moves onto that VLAN with the last of its hand-setup steps, but for a model managed on the LAN (see **Adopted**), whose steps, set up by hand too, leave it on the LAN untagged. It reaches the appliance (DHCP, DNS, RADIUS, and the appliance reads it over SNMP) and the internet at full speed, before Activate too, and no device of the household's; only an access group with management access, such as Home, reaches it. Every trunk carries its VLAN, before Activate too, when it is the only one. It is not an access group: nobody places a device in it, and it has no schedule or pause.
_Avoid_: management VLAN (as its name), infrastructure group, untrusted switch (a switch not trusted yet is not in this network)

**LAN subnet**:
The appliance's own network on its LAN side, untagged, and the first network the box serves: from first boot it is Home's group subnet too. The appliance takes its first address. Its DHCP server hands out addresses from it to every device before Activate, newcomers included, to Home's devices, and to the recovery group. From Activate on every other access group has a group subnet of its own, and a newcomer gets its address from Untrusted's, never from this one. The appliance picks it by itself, a random `192.168.x.0/24` that common home routers don't ship with. Before Activate it picks again when the network upstream turns out to be the same one, and Home's subnet goes with it; an owner's new subnet for Home before Activate takes the LAN subnet along the same way. From Activate on it stays, and a new subnet for Home leaves it where it is. A router activated before this was decided keeps Home on a group subnet apart from the LAN subnet ([ADR 0004](docs/adr/0004-homes-subnet-is-the-first-network.md)).
_Avoid_: LAN range, local network (as a name for it)

**Group subnet**:
The subnet of one access group, which the DHCP server hands its devices addresses from by their hardware address, from Activate on. Home's is the LAN subnet, from first boot. So traffic between groups passes the appliance for every device that keeps the address it was given. The appliance picks it as it picks the LAN subnet, apart from every other group's and, for every group but Home, from the LAN subnet, and takes its first address; the owner sees it on request and may change it. A device moved to another group gets a new address.
_Avoid_: group network, zone

**Reserved address**:
An address of a group subnet kept for one device, by its hardware address: the DHCP server gives it to that device and to nobody else. The owner may reserve any address of the subnet but the appliance's own, for a device that is offline or that the appliance has never seen too: that one is in the group whose subnet the address is in from the moment it turns up. A device moved to another group gets an ordinary address there, and its reserved one, which nobody gets meanwhile, again once it is back. A group's new subnet takes its reserved addresses along.
_Avoid_: static lease, DHCP reservation, fixed address (one a device sets by itself)

**Group VLAN**:
The VLAN that carries one access group's devices behind a reported or adopted switch or access point, with an ID the appliance picks and shows, which the owner may change to fit a switch set up by hand. The box's port to such a switch or access point carries every group VLAN tagged, and the Infrastructure network's VLAN; no other port carries any, since devices plugged in elsewhere never tag their traffic. Before Activate it carries the Infrastructure network's VLAN alone.
A group subnet is on its group VLAN and on the LAN untagged at once, whatever the household's switches and access points can do. An attachment point decides which of the two a device is on: one that puts it on its group VLAN (a port with MAC authentication, the Wi-Fi of an access point that gives each device its group VLAN), or one that leaves it on the LAN untagged (a port of the box, the box's own Wi-Fi, an inferred switch, a port without MAC authentication, the Wi-Fi of an access point that can't, bridged onto the LAN untagged). So where the access points are mixed, a device that roams between the two kinds keeps its address and its group's rules, and the box follows it within seconds without the device asking for anything; where every access point gives group VLANs, a device on Wi-Fi is on its group VLAN wherever it roams.
_Avoid_: group network, VLAN 1 (that is the LAN subnet, untagged)

**LAN bridge**:
The served ports joined into one network on the box, holding the appliance's address in the LAN subnet. A port is served when it is in the bridge: every port but the WAN and, until Activate, those the appliance hasn't yet listened on long enough to tell whether another router hands out addresses there (see "The WAN" in `docs/design/first-boot.md`). Another router's DHCP answers are blocked on the served ports, from Activate on (#312), and before it while one is heard, when the appliance's DHCP server answers nobody on the LAN untagged and serves only the VLANs (#318). Every other port takes a lease from upstream, each in a routing table of its own, and only the WAN's carries the box's traffic out.
_Avoid_: LAN interface, LAN switch (a switch is the household's)

**Internet check**:
Whether the internet comes through a line's upstream lease: the name of either of two check hosts resolves, and HTTPS opens to it with a certificate the appliance's trust store verifies. A captive upstream or a dead modem is no internet. The HAL checks every port with a lease, each over its own lease, never through the WAN's; a phone only while the internet port has no internet, since a check uses its data.
_Avoid_: connectivity check, ping test

**Line**:
A way the home's internet can go: the internet port, or a phone on the box's USB. One is in use at a time. It is worked out from what the HAL observes, never set, so it is no change of the configuration.
_Avoid_: uplink (a switch's port toward the router), connection (what a device has open to a server)

**Mobile internet**:
The internet a phone on the box's USB shares (USB tethering). The home uses it while its internet port has none, or alone where there is no internet port, unless the owner turned Mobile off. The phone is no port: it never joins the LAN, and it may be a device on the home's Wi-Fi at the same time.
_Avoid_: fallback (kept for the system version an upgrade goes back to), 4G, failover, backup WAN

**Heard**:
What the HAL has heard on the box's ports since it started: every hardware address a frame came in from, the box's own aside, with the port, a switch that only talks to other switches and a black-holed device included. Nothing is taken out until the HAL starts again. The recovery rests on it.
_Avoid_: seen (a device is seen once, for good), sniffed, discovered

**Presence**:
Whether a hardware address is on the LAN now: online once it has answered the box, offline when it no longer answers. The box asks again by itself, so a silent device that still answers stays online, and one that left is offline within a minute. Online, it is at the IPv4 address it answered at, when it answered over IPv4. A lease says nothing about it.
_Avoid_: connected, active, seen (a device is seen once, for good)

**Asking what it is**:
What the appliance does with each hardware address it hears online that is new, or heard at a new IPv4 address: it asks what answers at that address — over SNMP first, and if that doesn't answer, through any adoption driver that recognises devices on the LAN. A switch or an access point becomes infrastructure, trusted at once as reached by cable until it turns out to be reached over Wi-Fi, even one that asked for an address, which is then no device; anything else stays a device. One that doesn't answer is asked again only when it is heard at a new address, never on a timer. There is no scan: whatever sends a packet shows up by itself, as a new device (in Home before Activate, in Untrusted after), and a device that never sends one isn't found, unless it answers at a factory or fallback address declared by an adoption driver. A switch with no address on the LAN, still set up for another network, is found by what it says by LLDP or by its frames tagged with a VLAN its port doesn't carry, on the port it is heard on, and its owner is told to factory reset it. What is heard on the internet port belongs to the network in front of the appliance, and is never taken in.
_Avoid_: scan, search, network discovery (as a feature name)

**Link**:
A cable between two ports, each on an item of infrastructure, the box included: a switch's link to the box, or to another switch or access point. An **extender**, an access point that joins another's Wi-Fi, or the box's own, instead of a cable, is linked over that Wi-Fi: no port at either end, with the signal the access point hears it at. The appliance works links out by itself, from which of the box's ports heard a switch and from the LLDP neighbours, forwarding tables and access points' Wi-Fi clients it reads over SNMP. It reads every switch and access point it found, trusted or not, outside the Black hole (one in it keeps its place, in memory only: what it told before it went in, and the link last worked out to it, until it or anything behind it is heard or read elsewhere: the freshest observation wins, so each item is in one place), but what one nobody trusted yet tells only places things: its links, and where it and what is behind it hang. Only trust lets the appliance rely on what one tells: answering its RADIUS requests, strong separation on its ports, the box's port to it carrying the group VLANs, its hand-setup steps and its anomalies. A link is only what the appliance worked out: nobody confirms one or sets one by hand, and where it can't tell a link's port, that end is the item alone. On a reported switch the appliance works out from each port's links what the switch must be set to, and gives it as hand-setup steps.
_Avoid_: uplink, downlink (a link has no direction), connection

**Anomaly**:
Where the network doesn't carry out the appliance's plan, such as a reported switch that can't put devices on their group VLAN, several devices sharing one port of a reported switch, a reported switch whose settings don't match its hand-setup steps, or a cable that runs slower than both its ends can (where both tell what they can), or tagged frames the box drops since its port doesn't carry their VLAN (on the switch or access point that sent them, trusted or not), or the box's own radio refusing the household's Wi-Fi (on the router, saying what it refused; a revert it caused says so too). The owner sees it on the item, port or device, with why and, where the appliance can tell, what would fix it. A limitation the household may live with (a switch that can't put devices on their group VLAN, several devices on one port) names what accepting it keeps, and the owner may accept it, which closes it; a switch shows it can't put devices on their group VLAN only once a device connects on it without it asking the appliance's RADIUS server. A fault (a slow cable, settings that don't match the steps, dropped tagged frames, a refused Wi-Fi) can't be accepted: it clears itself once the appliance no longer sees it. Separation by group subnet behind an inferred switch on the box's own port is the plan there, not an anomaly. There is no minimum separation the appliance refuses to place a device below.
_Avoid_: warning, alert (alerts reach the owner outside the UI), error, drift (the HAL's word for a hand change on the box)

**Inferred switch**:
Something that joins several devices behind one port without saying what it is: an unmanaged switch, a computer running virtual machines, or a switch or access point the appliance hasn't found over SNMP. The appliance infers it when it hears several hardware addresses behind a port that has no LLDP neighbour; nobody adds one by hand. Its devices have weak separation.
_Avoid_: unknown switch, hub

**Floor plan**:
An image the owner puts behind the network map, of a floor or a building, any number of them, each on a **level**: 0 the ground floor, those above it from 1, those below it from −1. The owner **places** devices, switches, access points, the appliance and the Internet on it, or beside it: a placed item keeps its spot on the map, any other sits by what it hangs off. Extra information for the owner, no configuration: it is in no revision, and of the configuration files only in one with everything, and kept until a factory reset.
_Avoid_: blueprint, background, pin (an item is placed)

**Coverage**:
How well each access point's Wi-Fi reaches, drawn as heatmaps on the **floor plans**. Someone **measures** it with a phone, one **measured place** at a time, by tapping the plan where they stand. A signal there is as the phone heard the access point, or, marked, as the access point heard the phone. An access point that isn't among a place's signals was **not measured** there, which never means that it has no signal.
_Avoid_: survey, scan, dead zone, no signal (for what wasn't measured)

**Attachment point**:
Where a device joins the network: a port on the appliance or on a switch, an access point's Wi-Fi, or the box's own Wi-Fi, where the box has a radio. A device that moves keeps its access group; only its attachment point changes. A device can have several at once, one for each place where one of its hardware addresses is on the network now, as a laptop with its cable and its Wi-Fi both up: it is still one device, with a line to each. Two of its addresses at one place are one attachment point, never an inferred switch.
_Avoid_: level, port (too narrow), location

**Separation**:
How strongly an attachment point keeps an access group's devices apart from other groups' devices. It is strong when traffic between groups has to pass the appliance, and weak when devices can reach each other directly on the same wire or Wi-Fi. A device has the separation of the attachment point it is on now: one that roams from an access point that puts it on its group VLAN to one that bridges its Wi-Fi onto the LAN untagged goes from strong to weak, and back, with its address and its group's rules unchanged. On several at once, it has the weakest of theirs, since another group's device can reach it through that one. The box's own Wi-Fi is weak: one network, on the LAN untagged, for every access group, with one password. The box lets none of its devices reach another directly, and what one sends another passes its firewall, so their groups' rules hold between them; but they share the Wi-Fi itself, which a group VLAN each would not.
_Avoid_: level, security level, isolation level

**Country**:
The country the box is in, which the owner says on the wizard's Wi-Fi step of a box with a radio of its own, with the one the time zone suggests preselected, and changes in Settings. The box's own radio follows its rules: with it, a radio that has 5 GHz serves the household's Wi-Fi there, on channels that need no radar detection; without it, on 2.4 GHz, on a channel every country allows. Adopted access points keep what they have.
_Avoid_: region, regulatory domain (the kernel's rules for a country)

**Speed test**:
A measurement of how much the internet connection, or the way from the router to a switch or an access point, carries in each direction. It fills the line, so it runs only when someone starts it, one at a time. What a model can't measure says so, and shows its **port speed**: what the cable was agreed to run at, not what goes through it.
_Avoid_: benchmark, bandwidth test, throughput (alone)

## System

**Captive portal**:
How the appliance steers a device to its setup before the owner has set it up: every web request, on the setup Wi-Fi or on a port, lands on the appliance's setup in the device's own browser. It is a rule of the setup group. At the HAL the setup group is captive: the appliance's DNS answers every name with the appliance, at a TTL of 0, and plain HTTP to any address reaches the doorway. The doorway answers a request for any host but the appliance's own names with `302 Found` to `http://router.home.arpa/` (the name the appliance's own DNS answers on every system), never cached, because a redirected probe is what Windows, Android, Apple's systems and Firefox report as "sign in to this network"; a page in its place left Windows saying only "no internet". The rule and its sources (Microsoft's NCSI documentation, AOSP, Apple, Mozilla, RFC 8908, 8910 and 8952) are in `docs/design/first-boot.md`, "The doorway and the captive portal". It is never a login gate for internet access.
_Avoid_: splash page, login page, hotspot portal

**Platform**:
A combination of hardware and operating system the appliance runs on, such as a two-port x86 box with a given Linux base. A plugin is built for the processor alone (`x86-64` or `arm64`), and that is its platform.
_Avoid_: target, device (ambiguous with a household's devices)

**Image**:
What a platform's disk is written with: the operating system, the HAL, the core and the web UI, read-only and checked. It is built in one of two profiles: shipped, what owners run, with no login of any kind; and debug, the same plus a developer's way in.
_Avoid_: firmware (in the web UI's words for the installed version), OS image, build

**Slot**:
One of an image's two read-only system partitions, with its verity hashes, and on a Raspberry Pi its own boot partition. The image runs from one; an upgrade is written into the other.
_Avoid_: partition (alone), bank

**Install stick**:
The image written to a USB stick of 1 GB or more: the EFI system partition and one slot, nothing else. Booted from it, the box runs live; from there it can be installed onto the box's own disk, which then gets the full layout. The stick is never written to.
_Avoid_: installer, live USB, boot media

**Live**:
Running from the install stick, with the state in memory: a RAM drive for `/var` and the journal, so nothing is kept after power off. The box decides it once, at boot: it is live when the disk its slot came from has no `/var` partition. A box that runs from the card it was flashed to (a Raspberry Pi) is never live: the card is its drive, and it makes its own `/var` there at its first boot.
_Avoid_: demo mode, trial

**Core**:
Our system code running on the appliance: the plugin host and the hooks it offers, the store, the REST API, the web server and the HAL. It runs no plugin code itself. Its parts with a swappable implementation, such as the HAL and the store, are not plugins.
_Avoid_: backend, daemon, the system (taken by system versions)

**Hook**:
A named, versioned point where the core calls out to the HAL or a plugin, or where they call in.
_Avoid_: callback, endpoint, extension point

**HAL**:
The hardware access layer: the part of the core that reaches the box's own hardware through its operating system, behind one interface that is the same on every platform. It runs as a process of its own and is the only privileged part of the appliance, and it holds no business logic: the core decides, and the HAL carries that out as simply as it can. Each platform has its own HAL, which drives the packages that platform already has and unpacks, starts and stops plugins as the core tells it to. Switches and access points are not reached through it.
_Avoid_: hardware abstraction layer, platform adapter, driver, backend

**Drift**:
A difference the HAL finds when it reads an area of the box back and it no longer matches what the core handed it, such as a firewall rule edited by hand. The HAL puts the area back and tells the core, which only logs it.
_Avoid_: tampering, config drift

**Port table**:
Which interface is which port, by the numbers printed on the box. One general rule numbers a box's Ethernet ports: built-in NICs first (PCI NICs in PCI order, then the others, such as a Raspberry Pi 5's, in the order of their place on the board), then USB NICs by USB path. A hardware model has a table of its own only where the numbers on its case disagree, and a table may name interfaces by name, as the behaviour suite's does. A port stays a port while its NIC is unplugged.
_Avoid_: port map, interface list, port order

**Store**:
The core's database of the appliance's state, such as revisions, plugins' settings, the wizard's place, observations and statistics. It is the only source of truth: the HAL keeps nothing between boots but the plugins it unpacked on `/var` and their data, and runs none of them until the core names it.
_Avoid_: database, config

**Web server**:
The part of the core that serves clients the web UI, the REST API and the live updates over the WebSocket. Intent lives in the core, committed to the store or not, and live state in the HAL: the web server and the browser may cache some of it for the web UI's speed, and own none of it.
_Avoid_: frontend server, proxy

**Plugin**:
An installable package from one developer that brings one feature, such as Tailscale or the adoption of a family of switches. It is one **plugin file**, whose one program the HAL runs as an unprivileged, low-trust service in a root folder of its own; third-party software it needs, such as Tailscale's own programs, is among its files. It talks to the core through the **plugin interface**, never to the HAL, and brings nothing to the web UI: the core shows the settings it declares. A feature becomes a plugin when it brings third-party software, talks to hardware or services outside the box, or only some households want it; what the daily view and first boot need is the core's. New features start in the core and are moved out into plugins only once that pays off; adoption is the exception, kept apart from the core from the start (see **Adoption driver**). An **official plugin** is one maintained in this project.
_Avoid_: package (taken by the OS's packages), extension, add-on, app, bundle

**Plugin file**:
One version of a plugin for one platform as one signed file, `<id>-<version>-<platform>.wrenway-plugin`: its **manifest**, which says what the plugin is, what it needs of the appliance, which settings it declares and which files it has, then those files.
_Avoid_: package, bundle, payload

**Plugin index**:
The signed list of the plugins on offer and each version's file, which the appliance fetches from the project's repository.
_Avoid_: store (taken by the core's database), registry, catalog, repository

**Plugin interface**:
The calls by which the core asks a plugin which it is, configures it and asks how it is, `org.wrenway.Plugin1`. It has a version of its own, which decides whether a plugin fits an appliance.
_Avoid_: API, SDK, plugin protocol

**Filter**:
What a plugin has the appliance refuse the devices of the access groups an owner chose, such as adult sites: names, most of them from **lists of names** the core fetches, and addresses. The appliance's own resolver goes by it; the plugin only says what to refuse. It holds whether the plugin runs or not.
_Avoid_: block list (a list of names is one part of it), content filter, parental controls

**Adoption driver**:
The code that adopts one family of switch or access point models, through their own channels (SNMP, their web UI, their CLI), kept apart from the core, which knows no model and holds only what every adoption shares. Every adoption driver is meant to be an adoption plugin; until plugins can adopt, each is built into the appliance.
_Avoid_: recipe, infrastructure adapter

**Confirmed model**:
A model its adoption driver was tested on against a real unit.
_Avoid_: supported model, certified

**Untested model**:
A model an adoption driver says may work, such as a sibling running the same firmware line. The appliance offers **Adopt** for it as for a confirmed one, without a warning. Whatever the model and its firmware, the driver stops before its first change at anything it doesn't recognise, and the owner sets it up by hand instead.
_Avoid_: unsupported (that is a model with no adoption driver), beta

**Adoption plugin**:
A plugin that adopts one family of switch or access point models.
_Avoid_: recipe, infrastructure adapter

**Changeset**:
Several changes applied together, all or none, as one revision. It can be previewed first: a dry run that says what would change and what it may cut off, and keeps nothing on the appliance. A single change is a changeset of one.
_Avoid_: batch, transaction, draft

**Revision**:
The appliance's whole state as anyone set it (configuration, daily state such as pauses and placements, accounts and agent grants), saved each time a change is applied, with when, who and what changed. The appliance keeps as many as its storage allows. What the appliance only observes, such as which devices it has seen, is not part of a revision.
_Avoid_: version (kept for system versions), snapshot, commit

**Platform log**:
The platform's own standard log, on Debian the journal (which syslog reads): what the appliance hears (devices and switches found, online and offline, DHCP and RADIUS requests and their answers, links worked out) and what it does by itself (a schedule's block starting and ending, an unconfirmed change reverted, a port bounce, a RADIUS Disconnect, drift put back), and sign-ins, sign-outs and refused sign-ins. Every change people make is a revision instead, in History. Wrenway keeps no log of its own in the store.
_Avoid_: event log, audit log

**Rollback**:
Returning the appliance to an earlier revision, exactly as it was then. A rollback is itself a new revision, so it can be undone.
_Avoid_: undo (alone), restore (kept for backups), fallback (kept for system versions)

**Risky change**:
A change that may cut someone off from the appliance's management: a rollback, the WAN, a group's management access, moving a switch or an access point into the Black hole, a restore on a router with History, or anything a preview says may cut the caller's own management access. It is applied at once and stays pending in the confirm window.
Adopting a switch is not one: it changes the switch, not the appliance, and confirms itself once the appliance reaches it on the Infrastructure VLAN.
_Avoid_: dangerous change, unsafe change

**Confirm window**:
The time, 90 seconds by the appliance's clock (Activate's over the box's own Wi-Fi: 6½ minutes, to join the household Wi-Fi by hand), during which a risky change is pending. Any client that reaches the appliance under the new state confirms it by itself, whichever device made the change: it is enough that some device can still manage the appliance; if nobody confirms, the change reverts, and the revert is a revision of its own. Every change made while it is open joins it, whoever makes it and whether or not it is risky, and restarts the 90 seconds; the changes in it are confirmed or reverted together, all or none. Every client shows a warning banner while it is open. A client waits until the HAL has taken the changes, then opens a new connection and confirms the latest revision it proved. A later change needs a fresh connection.
_Avoid_: grace period, timeout, trial

**Revert notice**:
What the appliance keeps of the latest confirm window that reverted because nobody confirmed it in time: what it held and when. Every page shows it, red, until someone dismisses it, which clears it for every page; it survives a restart. A newer revert takes its place. A page that can't reach the appliance at the deadline doesn't have it yet: it says, orange, that the appliance reverts the change, until it reaches the appliance again.
_Avoid_: revert alert, rollback notice

**Fallback**:
Returning the appliance to the system version it ran before an upgrade: automatically, when the new version fails its trial or the box restarts before the trial kept it, or because the owner goes back to it, which the owner can do until the next upgrade. The appliance comes back with the configuration it had before that upgrade; changes made since are lost, and the owner is told.
_Avoid_: rollback (kept for returning to an earlier revision), revert, downgrade

**Trial**:
A new system version's run after an upgrade, until it is kept: it is kept once it has been healthy for three minutes and has forwarded a connection between the LAN side and the WAN with traffic both ways (before Activate, health alone), however long that takes. A failed check, or a restart for any reason before then, is a fallback. Going back to the previous version is tried the same way.
_Avoid_: test boot, probation, confirmation (kept for the confirm window)

**Upgrade file**:
One platform's new system version as one signed file, `wrenway-<version>-<platform>.img.zst`, which the box writes into its other slot: from a USB stick or fetched from the project's releases, and later from a browser upload. It is the image itself, compressed, its signed manifest in it: the file that installs a box upgrades one.
_Avoid_: firmware file, update package, bundle, image (kept for what a disk is written with)

**Signers file**:
The list of release keys official upgrade files may be signed with, signed by the project's offline root. Every image and every upgrade file carries one; a box takes the newer of its own and the one a file carries, and learns a change by running a release that carries it.
_Avoid_: keyring, trust list (trusted is kept for switches and access points), release policy

**Development key**:
The key development builds sign their upgrade files with, public on purpose, in the repository. Development images take files signed with it; official images never do.
_Avoid_: test key, debug key (debug is a profile)

**Factory reset**:
Returning the appliance to first boot: its configuration, accounts, sessions, agent grants, certificate, logs and statistics are wiped, and so are the leases the DHCP server handed out; the installed system version is kept. Nothing is routed again until the owner activates it. From the web UI it ends by shutting the box down, ready to hand on: from the Settings tab with the admin password, or without it during a recovery. A power cut in the middle never leaves it half done: the box finishes it at its next start.
_Avoid_: reset (alone), wipe, reinstall, fallback

**Recovery**:
Regaining access with proof that someone is at the box: for the first 10 minutes after the box boots, when the HAL has heard one device on its ports for a minute and nothing else (no other device, no switch talking, no router upstream), that device may sign in whatever its access group, which moves it into Home (the recovery sign-in), restore a configuration file with that file's password, or factory reset the box without the password. From Activate on it reaches the appliance's management meanwhile through the recovery group, which reaches nothing else. Once anything else is heard it stays closed until the box boots again. A device on the box's own Wi-Fi is never admitted, and an activated box never opens its setup Wi-Fi again. So a box with one port, whose port is the internet, has no recovery: its card is flashed again, and its saved configuration restored at first boot. There is no password reset.
_Avoid_: rescue mode, password reset, recovery mode

**Configuration file**:
The router in one file, encrypted with the admin password: everything in the store (configuration, accounts, History, sessions, everything observed), and the box it was made on. The owner chooses whether it holds the **settings**, which is that, or **everything**: the usage, the sites, the floor plans and what each plugin keeps (such as its sign-in) too, so that a router restored from it signs in as the one that was saved. Not the certificate or its private key: they belong to the box. The owner downloads it from the Settings tab, and restores it in the danger zone, at first boot, or during a recovery. A restore warns first when the file comes from another box. On a router with History it is a risky change: unless confirmed it goes back to what the router had. It is the manual backup; a readable, editable "configuration as code" export is something else.
_Avoid_: backup (alone), export, config

**Restore**:
Putting a configuration file back on a router. On a router with History, the file's configuration becomes a new revision, "Restored a configuration", which can be rolled back as any other; the router keeps its History, sessions, certificate and what it observed. What a file with everything brings beside the settings takes the place of the router's own once the restore is confirmed. The owner may restore the settings alone from such a file. On a router without History yet (first boot, after a factory reset, live before Activate), the file replaces everything in the store, History included, and is kept at once: it is no risky change, since the only way back would be the empty first boot. Either way the router keeps its own certificate.
_Avoid_: rollback (kept for revisions), import, load

## Development and testing

**Mock HAL**:
A stand-in for the HAL inside the core's unit tests, which answers each hook call and records it.
_Avoid_: fake HAL, stub HAL

**Hardware simulator**:
A stand-in for the HAL, in a program of its own, that answers the core's hook calls and reports simulated devices, leases and events, so the real core, REST API and web UI run with no hardware and no VM. Its switches, access points and printers answer the core over SNMP from addresses of their own, where they are heard online, on the computer's loopback. An agent drives it through its interface and a person through its command line. It only knows what some test has needed so far.
_Avoid_: simulated HAL, fake router, emulator, CLI HAL

**Agent-driven HAL**:
The hardware simulator driven by an AI agent, while the same agent drives the core through the REST API or the MCP server. It lets an agent develop the core's workflows with no hardware and no VM.
_Avoid_: AI HAL, relay

**Behaviour suite**:
The tests every HAL must pass. They play the core against one HAL with its platform's real packages and check the effects as real network traffic.
_Avoid_: conformance tests, HAL tests

**Smoke test**:
A test of a whole, unchanged image of the appliance, with only the world outside it simulated: the ISP, clients, cables and power.
_Avoid_: end-to-end test, integration test

**Lab**:
Where a person tries the appliance's unchanged image by hand, in virtual machines on a developer's computer with real internet, logging into clients and using the network from behind it. It is for trying the router, not for scripted tests.
_Avoid_: VM lab (the deferred design for scripted tests), test bench (kept for real hardware), sandbox

**Topology**:
A description of what a test is wired to: the appliance and its ports, the ISP, the clients and any switches, and what plugs in where.
_Avoid_: scenario (kept for the test steps), setup, network

**Testbed**:
What a scripted test drives, whatever backs it: the behaviour suite's container of the HAL's platform, the hardware simulator or a real bench, and virtual machines if map 4 brings them back. Tests reach ports, the ISP, clients, cables, power, the console and the appliance's API only through it.
_Avoid_: target, environment
