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
A phone, computer, TV or other thing of the household's that uses the network, as opposed to the infrastructure it connects through. The appliance knows a device by the hardware addresses it has used and, later, by its own Wi-Fi key. A new address counts as the same device only when the appliance has proof, such as the session of a signed-in browser; otherwise it is a new device in Untrusted.
_Avoid_: client, host, station, endpoint

**Access group**:
A named set of devices that share the same network rules: which other groups they may reach, whether they may reach the appliance's management, internet schedules, filtering and speed. Every known device belongs to exactly one access group.
_Avoid_: zone, profile, network (as a synonym)

**Untrusted**:
The access group a device lands in when the appliance doesn't recognise it. A state for observing a device, not banning it: it keeps a throttled internet connection, is isolated from every other device and from the appliance's management, and its DNS lookups are logged. It is built in: it can't be deleted, renamed or given other rules, but it can be opened, paused and scheduled, and a device can be moved back into it.
_Avoid_: guest, quarantine, blocked

**Management access**:
The access-group rule that lets a group's devices reach the appliance's management (the web UI, the API, the MCP server). The first device attached at install lands in a group that has it; Untrusted never has it.
_Avoid_: admin network, role (a role belongs to a person)

**Visitors**:
The access group for guests' devices: good internet speed, isolated from each other and from the home's own networks. A deliberate placement, not a trusted device. It is built in, like Untrusted: it can't be deleted, renamed or given other rules.
_Avoid_: guest (ambiguous with Untrusted)

**Black hole**:
The access group for devices that must stay off the network for good, such as a visitor who should not come back. A device there seems to be online, but all of its traffic is logged and silently discarded, with no feedback of any kind.
_Avoid_: blacklist, ban, blocked

**Promotion**:
Moving a device from Untrusted into another access group, done by a person from a phone.
_Avoid_: validation, approval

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
_Avoid_: screen time, usage

**Family view**:
The page where a person sees access groups and their schedules, pauses groups, uses overrides and sees time online. Every access group with schedules appears the same way; nothing is tied to particular people.
_Avoid_: parent page, kids' page

## Network

**Infrastructure**:
The appliance and the household's switches and access points, which devices connect through.
_Avoid_: network gear, equipment, unit, node (one item is simply a switch or an access point)

**Adopted**:
A switch or access point whose model is on the supported list, so the appliance configures it and keeps it configured; the owner only connects it. A plugin extends the list.
_Avoid_: managed (a managed switch is one that can do VLANs), taken over

**Reported**:
A switch or access point the appliance doesn't configure. It shows as reachable, with whatever status the appliance can read, and the owner configures it by hand.
_Avoid_: unmanaged, unsupported

**Attachment point**:
Where a device joins the network: a port on the appliance or on a switch, or an access point's Wi-Fi. A device that moves keeps its access group; only its attachment point changes.
_Avoid_: level, port (too narrow), location

**Separation**:
How strongly an attachment point keeps an access group's devices apart from other groups' devices. It is strong when traffic between groups has to pass the appliance, and weak when devices can reach each other directly on the same wire or Wi-Fi. A device has the separation of the attachment point it is on now.
_Avoid_: level, security level, isolation level

## System

**Captive portal**:
How the appliance steers a device to its setup before the owner has set it up: every web request, on the setup Wi-Fi or on a port, lands on the appliance's setup in the device's own browser. It is never a login gate for internet access.
_Avoid_: splash page, login page, hotspot portal

**Platform**:
A combination of hardware and operating system the appliance runs on, such as a two-port x86 box with a given Linux base.
_Avoid_: target, device (ambiguous with a household's devices)

**HAL**:
The contract between the management system and the platforms: what the system may ask for and what a platform promises back.
_Avoid_: driver layer, backend

**Platform adapter**:
The code that fulfils the HAL on one platform by driving the packages that platform already has. Others can write their own.
_Avoid_: driver, mapping layer, port

**Plugin**:
An add-on that brings functionality beyond the core, such as a VPN. An **official plugin** is one maintained in this project.
_Avoid_: extension, add-on, app

**Revision**:
The appliance's whole state as anyone set it (configuration, daily state such as pauses and placements, accounts and agent grants), saved each time a change is applied, with when, who and what changed. The appliance keeps as many as its storage allows. What the appliance only observes, such as which devices it has seen, is not part of a revision.
_Avoid_: version (kept for system versions), snapshot, commit

**Rollback**:
Returning the appliance to an earlier revision, exactly as it was then. A rollback is itself a new revision, so it can be undone.
_Avoid_: undo (alone), restore (kept for backups), fallback (kept for system versions)

**Fallback**:
Returning the appliance to the system version it ran before an update: automatically, when the new version doesn't prove healthy within its first boots, or because the owner chooses it. The appliance comes back with the configuration it had before that update; changes made since are lost, and the owner is told.
_Avoid_: rollback (kept for returning to an earlier revision), revert, downgrade

**Factory reset**:
Returning the appliance to first boot: its configuration, accounts, sessions, agent grants, certificate, logs and statistics are wiped, and the installed system version is kept. Nothing is routed again until the owner activates it.
_Avoid_: reset (alone), wipe, reinstall, fallback
