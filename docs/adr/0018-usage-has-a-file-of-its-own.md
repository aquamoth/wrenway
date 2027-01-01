# Usage has a file of its own, beside the store

**Status: accepted** ([#386](https://github.com/aquamoth/wrenway/issues/386), [#387](https://github.com/aquamoth/wrenway/issues/387)), 2026-12-24.

The appliance counts what every device, access group and port of its own sent and received, by the hour, and keeps it for good. That is some 20 MB a year for a busy home, written every few minutes, and nobody set any of it. Everything else the core keeps is in the store, which the configuration file holds whole.

**It is kept in `traffic.sqlite`, an SQLite file beside the store, with a connection and a lock of its own.**

- **The configuration file stays small and carries no usage.** A restore, here or on another box, leaves the usage the box has as it is, and so an install from the live stick begins with none.
- **Reading a year of it never holds the store's lock**, so no change and no page waits for a chart.
- **An upgrade keeps it**: the state's whole directory is copied to the other slot before the trial boot. **Going back** to the previous version goes back to that slot's own usage, as to its configuration: what was counted since the upgrade isn't in it.
- **A small disk keeps a year of it**, and never more than half of the disk ([#373](https://github.com/aquamoth/wrenway/issues/373)).
- **On a home router's own flash it isn't kept there at all**, since flash takes only so many writes: `--usage-in` names a directory in memory, and it starts over when the box restarts.
- **A factory reset erases it**, with SQLite's files beside it and one set aside.
- **It never keeps the core from starting or working.** A file that is damaged, found as it is opened, written or read, or that a newer core wrote, is set aside as `traffic.sqlite.unreadable` (the one before goes), and a new one begun. One that can't be opened for another reason, such as a full disk, is left alone: it is counted in memory until the file opens, and then goes on from the counters in it. A write that fails is logged and made again with the next.
- **A power cut may lose the last few minutes**, never the file: it is written every 5 minutes, what was counted and the counters it was counted by in one transaction.

**Amended** ([#400](https://github.com/aquamoth/wrenway/issues/400)), 2027-01-01: a configuration file with **everything** holds the usage too, copied by SQLite while the core goes on counting, and a restore of it takes the place of the usage the box has. The one with the settings alone is as above, and stays small.

## Considered options

- **In the store:** the configuration file would grow by the year and tell whoever opens it when somebody was home, and every restore and image of the store would carry it.
- **In the store, left out of the configuration file:** a file that is the store "but for" some tables, and a restore that has to bring them over, for the sake of one file fewer. The store's lock would still be held for every chart.
- **A time series database:** a daemon more to ship, secure and upgrade, for a few million small rows.
