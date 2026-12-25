# A plugin names what to filter, and the router filters

**Status: accepted** ([#383](https://github.com/aquamoth/wrenway/issues/383)), 2026-12-25.

A parent wants adult sites kept from the children's access group, as a plugin to install. A plugin runs shut in: it never talks to the HAL and has no say over the router's DNS. So something has to reach from the plugin to the resolver.

**A plugin says what to refuse, and to whom: the addresses of lists of names, some names of its own, and which of its settings holds the access groups. The core fetches the lists, keeps them, and hands the HAL names. The router's own resolver refuses them.** What a plugin says is part of its status (`Status.filter`, plugin interface 3), so there is no new call and no new power: a plugin can't see a lookup, and can't answer one.

So **blocking doesn't depend on the plugin running.** The core remembers what the plugin last said, and has the lists on the disk. A plugin that stops, hangs or is being updated changes nothing, and a router that starts without the internet refuses the same names, before it lets any device through. Blocking ends when the owner takes the group away or removes the plugin.

## Considered options

- **A resolver in the plugin**, as Pi-hole and AdGuard Home are. Everything a child's tablet looks up would go through a program that may stop, and then either the filter or the child's internet is gone. It would also be a second resolver beside Unbound, with its own cache and its own mistakes.
- **The plugin fetches the lists and hands over the names.** They are five megabytes, and an answer of a plugin's is at most 64 KiB. The core would have to keep them all the same, for a start without the internet, so the plugin would only be a detour.
- **The lists in the plugin's file**, with a new version for each new list. The lists change every day, are under a licence of their own (GPL-3.0), and would be as old as the last release.
- **In the core, without a plugin.** Not every household wants it, and there is more than one good list. The owner wanted a plugin.

## Consequences

- Any plugin of interface 3 may filter, several at once. What any of them refuses a group is refused.
- The core reaches the addresses a plugin names, `https` alone. That is no more than the plugin could do itself.
- The lists take memory in the resolver, not in the plugin, so a plugin that filters counts it in what it says it needs.
- It works by names. A site is refused whole, never a page of it, and an app that brings its own addresses isn't seen. The ways around it that have a name or a known address are refused too.
