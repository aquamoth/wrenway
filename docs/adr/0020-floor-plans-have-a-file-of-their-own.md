# Floor plans have a file of their own, beside the store

**Status: accepted** ([#419](https://github.com/aquamoth/wrenway/issues/419)), 2026-12-24.

The owner can put floor plans of the home behind the network map, and place items on them. The images may be several megabytes each, and where things are drawn changes nothing about how the network works.

**They are kept in `floor-plans.sqlite`, an SQLite file beside the store, with a connection and a lock of its own**: the images, the plans, and where items are placed.

- **They are no part of the configuration.** Arranging the map makes no revision, opens no confirm window, and can't be rolled back. The configuration file holds none of it, so it stays small: what goes in it is the network's.
- **A restore leaves them** as they are on the router that has them; one on another router begins with none.
- **An upgrade keeps them**, since the state's whole directory is copied to the other slot. Going back goes back to that slot's own.
- **A factory reset erases them**, with SQLite's files beside the file and one set aside.
- **They never keep the core from starting.** The file is opened when it is first asked for. One that is damaged, or that a newer core wrote, is set aside as `floor-plans.sqlite.unreadable` (the one before goes), and a new one begun.
- **What was uploaded is never kept or served**: an image is decoded and encoded again from its pixels, at most 2400 a side, as an icon is.

**Amended** ([#421](https://github.com/aquamoth/wrenway/issues/421)), 2026-12-29: what the Wi-Fi was like at each place someone measured is in the file too. It is of a place on a plan, so it goes with the plan, and everything above holds for it.

**Amended** ([#400](https://github.com/aquamoth/wrenway/issues/400)), 2027-01-01: a configuration file with **everything** holds the floor plans too, and a restore of it takes the place of those the router has. They are still no part of the configuration: none of it is in a revision.

## Considered options

- **In the store**, as any setting: every revision would hold every place, and the configuration file the images.
- **In the store, left out of the configuration file:** a file that is the store "but for" some tables, which [ADR 0018](0018-usage-has-a-file-of-its-own.md) turned down for the usage.
- **In the browser:** a phone and a laptop would each have a map of their own.
