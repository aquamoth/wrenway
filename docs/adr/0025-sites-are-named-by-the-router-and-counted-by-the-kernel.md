# Sites are named by the router itself, and counted by the kernel

**Status: accepted** ([#389](https://github.com/aquamoth/wrenway/issues/389), [#390](https://github.com/aquamoth/wrenway/issues/390)), 2026-12-25.

A parent wants to see how much each child used YouTube, Roblox and the like, by the week and the month. The owner decided that every site counts, not a list of chosen services; that it is built in, and off until turned on for an access group; and that only signed-in admins see it.

**The router reads the server's name in the first packets of each connection, or in the answers to the device's lookups, and lets the kernel count each connection's bytes. It keeps minutes and megabytes for each device, site and day, for a year, and nothing finer.**

- **Named in the HAL, judged in the core.** The HAL tells what each device carried with each server, by the server's name, about once a minute (`Counters.Servers`). Which site a name belongs to, and whether a minute counts, is the core's, the same on every platform.
- **Nothing is opened or held up.** The firewall copies a connection's first packets and the DNS answers to the HAL, only of the groups that count. The names stand in them unencrypted; no traffic is decrypted, and none waits for the HAL.
- **A minute counts for a site** when it carried at least 100 KB in it and a tenth of all the device carried. Pauses of up to five minutes between two such minutes count too. That alone brought 246 domains of 24 ordinary sites down to 29, with no list to look after ([research](https://github.com/aquamoth/wrenway/issues/388)).
- **Two tables of our own say which site it is.** `services.tab` joins the domains of well-known services under the name people use, and those of adverts under Other. A domain that isn't in it is its own site, so the table never decides what is counted. `suffixes.txt`, from Mozilla's Public Suffix List, tells where a registered domain begins.
- **The numbers are in a file of their own**, `sites.sqlite`, beside the usage ([ADR 0018](0018-usage-has-a-file-of-its-own.md)) and for the same reasons. Erasing a group's or a device's, a forgotten device that is heard again, and a factory reset take them off the disk. A damaged file is deleted, not set aside. A configuration file with everything holds them ([#400](https://github.com/aquamoth/wrenway/issues/400)), encrypted with the admin password: erasing them on the router doesn't reach a file downloaded before.

**What it can't see:** a virtual private network, iCloud Private Relay, or encrypted DNS and encrypted names at once. And it is always time on the network, not time in front of the screen.

## Considered options

- **nDPI**, a library that recognises programs by their traffic: it found no more than the names do, didn't know Minecraft, takes 100 MB of memory, and some parts of it need a paid licence for business use.
- **Lists of services others keep**, such as AdGuard's: the terms don't fit ours.
- **Counting bytes for each device and server in nftables**, as the device counters do: servers are shared between sites, so 5 % of the bytes got another site's name, and 68 % of Minecraft's.
- **A plugin**: the HAL has to read the packets, so the core would need the same call anyway.
