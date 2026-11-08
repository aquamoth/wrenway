# Wrenway

A management system for a home router appliance, built for households with one technical owner and family members who only ever use a phone. These are the words used across the map, tickets and specs; use them and avoid the listed synonyms.

## People

**Owner**:
The person who sets up and runs the appliance for a household. Technical enough to drive an AI coding agent, not necessarily a network engineer.
_Avoid_: admin (as a person), IT person, power user

**Household member**:
A person who uses the appliance's daily features from a phone without configuring the network.
_Avoid_: end user, parent, family member (as a role)

**Root account**:
The first account, created at first boot, with every right. The owner holds it.
_Avoid_: admin account, superuser

## Devices and groups

**Access group**:
A named set of devices that share the same network rules: which other groups they may reach, internet schedules, filtering and speed. Every known device belongs to exactly one access group.
_Avoid_: zone, profile, network (as a synonym)

**Untrusted**:
The access group a device lands in when the appliance doesn't recognise it. A state for observing a device, not banning it: it keeps a throttled internet connection, is isolated from every other device, and its DNS lookups are logged.
_Avoid_: guest, quarantine, blocked

**Visitors**:
The access group for guests' devices: good speed, isolated from each other and from home devices apart from explicit exceptions such as casting to a TV. A deliberate placement, not a trusted device.
_Avoid_: guest (ambiguous with Untrusted)

**Promotion**:
Moving a device from Untrusted into another access group, done by a person from a phone.
_Avoid_: validation, approval

## Rules over time

**Schedule**:
A time-based rule on an access group that limits its internet access, completely or for some categories or named services.

**Override**:
A temporary change to one schedule's effect that ends by itself and leaves the schedule untouched: pause now, extra time, or skip one scheduled pause.
_Avoid_: rule change, editing the schedule

**Override rights**:
Which access groups' schedules a person may override.
_Avoid_: manager, parent

**Time online**:
How long an access group's devices had internet activity above a threshold, per day, week and month. Shown, never enforced.
_Avoid_: screen time, usage

**Family view**:
The page where a person sees the schedules of access groups, uses overrides and sees time online. Every access group with schedules appears the same way; nothing is tied to particular people.
_Avoid_: parent page, kids' page

## System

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
