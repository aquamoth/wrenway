# The REST API

The domain model behind the REST API, as settled by [Grilling: the domain model behind the REST API](https://github.com/aquamoth/wrenway/issues/15). Every operation is available here; the web UI, the MCP server, the CLI and later native apps are all clients of it. Vocabulary is in [`CONTEXT.md`](../../CONTEXT.md).

## Principles

- **Simple rules over special cases.** This is a household router. Where a plain rule works, there are no exceptions to it.
- **One API for every client.** The web UI calls the REST API directly, with no session API of its own. It is tested against the same surface as everyone else.
- **The appliance computes, clients show.** Anything derived (is a group paused, limited by a schedule, or free; when is its next block) comes from the appliance, so no two clients can disagree.

## Resources

Each resource has two parts:

- **`spec`**: what people set. Clients write it.
- **`status`**: what the appliance observes and derives. Only the appliance writes it.

Time series (usage, time online, the DNS lookups of devices in Untrusted) are read-only metrics under the resource they belong to, not part of `status`.

Everything sits under `/api/v1`:

| Resource | `spec` | `status` and actions |
| --- | --- | --- |
| `accounts` | role, password | sessions (list, sign out) |
| `agents` | linked agents and their grants | revoke |
| `devices` | name, icon, type, access group, paused | online, addresses, attachment point (an item of infrastructure and its port), Wi-Fi signal (`signal_dbm`, while online, from an access point that lists its Wi-Fi clients over SNMP, [#155](https://github.com/aquamoth/wrenway/issues/155)), rate, link speed, first and last seen, separation; usage metrics; DNS lookups while in Untrusted |
| `groups` (access groups) | name, icon, which groups it may reach, management access, filtering, speed, paused; VLAN and subnet (allocated automatically, changeable, technical) | built in (can't be deleted), fixed (keeps its name and rules); paused, limited or free, and its next block; time online |
| `schedules` | name, access groups, blocks (days, start, end), active | running and next block; `overrides` beneath it: skip the next block, delay by 30 minutes, end the running one |
| `infrastructure` | kind (appliance, switch, access point, inferred switch), name, adopted or trusted (Reported) or neither; access group when not adopted, so the Black hole works for it too (none for the appliance and an inferred switch, which nobody sets up) | online, model, firmware, separation; how the latest check went; `ports` (each with its speed, what both ends can do, and its link or its one device; the appliance's, [#145](https://github.com/aquamoth/wrenway/issues/145), and a reported switch's or access point's, as it tells over SNMP, [#148](https://github.com/aquamoth/wrenway/issues/148)); on a reported switch or access point each port's `role` in the plan (`trunk`, `mab`, `untagged`) and `hand_setup`, the hand-setup steps with the router as RADIUS server and the secret ([#151](https://github.com/aquamoth/wrenway/issues/151)) and `radios` beneath it, which are the attachment points; scan and adopt as jobs, and check, a short request ([#49](https://github.com/aquamoth/wrenway/issues/49)) |
| `wans` | which port (picked automatically until Activate, unless the owner sets it by hand) | DHCPv4 lease, internet reachable; the box's ports, and the other ports where another router hands out addresses |
| `wifi` | the household network (name, code); the setup Wi-Fi until Activate | which access points serve it |
| `links` | confirmed (`PATCH /links/{id}`); a link set by hand (`POST /links`, its two ends), where the appliance got one wrong or couldn't see it, which wins over what it works out ([#149](https://github.com/aquamoth/wrenway/issues/149)) | a link between two ports, each on an item of infrastructure (the appliance's, `appliance`, included), the end nearer the appliance first, which is its id (`appliance:3`); where the appliance worked it out from (`box_port`, `several_addresses`, and between reported switches `lldp` or `forwarding_table`, [#148](https://github.com/aquamoth/wrenway/issues/148)), or `by_hand`; its speed and what both ends can do ([#145](https://github.com/aquamoth/wrenway/issues/145)); its last test; test as a job |
| `anomalies` | accepted (`PATCH /anomalies/{id}`), which closes it ([#151](https://github.com/aquamoth/wrenway/issues/151)) | where the network doesn't carry out the appliance's plan: its kind (`no_group_vlan`, `shared_port`, `slow_cable` ([#152](https://github.com/aquamoth/wrenway/issues/152)): a cable slower than both its ends can, on its port nearer the appliance, the box's own included) and the item or port it is on, which together are its id (`shared_port:1:3`, `slow_cable:appliance:3`), why, and what would fix it; never behind an inferred switch on the appliance's own port; owner only |
| `setup` | the wizard's place | who drives setup; take over, activate |
| `system` | none | version, whether an update exists and how severe; update (job), fallback, restart, factory reset (with the admin password again); `configuration`, the configuration file, downloaded with the admin password, and `restore`, which takes one back ([#118](https://github.com/aquamoth/wrenway/issues/118)); whether it runs `live` from the install stick, the disks it may then be installed onto, and `install` (job) ([#121](https://github.com/aquamoth/wrenway/issues/121)); `recovery` beneath it: whether it is open to the device asking, the factory reset without the password, and a restore with the file's password, all before sign-in ([#64](https://github.com/aquamoth/wrenway/issues/64)) |
| `revisions` | none | list; roll back (owner only) |
| `changesets` | none | preview, apply, confirm; `reverted`, the revert notice of the latest window nobody confirmed, until a client dismisses it ([#131](https://github.com/aquamoth/wrenway/issues/131)) |
| `jobs` | none | state, progress, result, who started it |
| `events` | none | the WebSocket: subscribe to any resource or collection |
| `plugins/<plugin>/…` | the plugin's own | none |

Notes on the nouns:

- **Accounts, not people.** Children have no account; their access groups stand for them.
- **No word for "a switch or an access point".** They are items of `infrastructure` with a kind. The appliance is one too (`appliance`), so "which port is this device on" works the same on the box and on a switch, and so is an inferred switch (`inferred-appliance-3` behind the appliance's port 3), which the appliance works out from several hardware addresses heard behind one port. Only a switch or an access point a scan found is set up by hand: a change or a check of the others is refused (`422` `not_set_up_by_hand`).
- **No VLAN or interface resources.** An access group owns its VLAN and subnet. The UI shows the subnet and the VLAN ID only as technical details on the group's sheet, behind a disclosure, where the owner may change either to fit a network or a switch already set up; the API serves both.
- **`wans` is a collection** holding one item for now, so a second WAN isn't ruled out.
- **A device** has an id of the appliance's own and a list of the hardware addresses it has used (later also its own Wi-Fi key). A new address is merged into an existing device only on proof, such as the session cookie of a signed-in browser. Otherwise it is a new device in Untrusted, and the stale one ages out. There is no merging by hand for now.
- **A pause** is `paused` in the `spec` of an access group or a device. **An override** belongs to one schedule and one of its blocks.

## Transport

- **Writes and actions go over HTTP:** `POST`, `PATCH` and `DELETE`. Each request gets one clear answer, which matters when a connection drops during a Wi-Fi rename or a confirm window.
- **Reads go over HTTP `GET`, or by subscribing on the WebSocket** at `/api/v1/events`. A subscription sends the current state and then every change, so the web UI never polls. Events the appliance only observes (a new device, an access point going offline, a confirm window running out) arrive on the same socket.
- **The socket has a heartbeat.** As it opens, and every 2 seconds from then on, the appliance sends `{"topic": "heartbeat", "now": …}` on every open socket, subscribed or not. `now` is what the core's clock reads (below). It is no topic (nobody subscribes to it), so clients skip it but for `now`. A client that hears nothing at all for about 5 seconds has lost the appliance even when the socket still seems open, as when a cable is pulled and nothing closes the connection: it gives the socket up and opens a new one. A heartbeat needs no session check, so it costs the appliance one small write per socket. It is in the OpenAPI document as a variant of `ServerMessage`.
- **A write may carry a deadline**, so a request its client gave up never acts later. A client that gives up after a while (the web UI does after 8 seconds) can't stop its bytes: after a cable was out, or the core stalled, they still reach the core once the way is clear, and it would act on them behind the back of a client that already said the request failed. So a write may carry `Wrenway-Deadline`, and the core refuses one that arrives later than that, at once and doing nothing: `412` with the code `too_late` ("This request reached the router after its deadline, so nothing was done."), and it logs it. Settled by [#106](https://github.com/aquamoth/wrenway/issues/106):
  - The deadline is told by **the core's clock**, never the client's, so the two clocks never have to agree: every heartbeat says what the core's clock reads (`now`), the client keeps the difference to its own clock, and states each deadline in the core's time. A heartbeat that took a while to arrive only makes the deadline a little earlier.
  - The core's clock is **a stopwatch, not a time of day**: milliseconds since the core started, moving at the pace of real time whatever the wall clock does (a time zone, the clock set by hand, or stepped by NTP after a boot). So it isn't the HAL's clock, which every time of day the core tells comes from, and setting the simulator's clock doesn't move it. A core that starts again starts it from naught, but no request outlives the core it was sent to: its connection goes with it. The web UI forgets the difference when its socket closes, and takes it afresh from the new socket's first heartbeat, which comes as it opens.
  - The web UI gives each write 6 seconds to arrive, leaving 2 of its 8 for the work and the answer. Before its socket has said the core's clock, a write goes without a deadline.
  - **Without the header a write is taken as before**, whenever it arrives: the CLI, an agent or a script that waits for its answer however long it takes needs none. A deadline that is no number is refused with `400` `invalid_deadline`. Reads never look at it.
- **Long actions are jobs.** Scan, adopt, a link test and a firmware update answer `202` with a job; its progress arrives on the socket. A scan is `POST /infrastructure/scan`; while one runs, starting another answers that one. Checking one switch or access point set up by hand (`POST /infrastructure/{id}/check`) is no job: it reads one address, a second or two at most, and answers when it is done. Jobs are kept only while the appliance runs: what a job did is kept where it belongs, such as the switches and access points a scan found in `infrastructure`, and the devices with a fixed address it found in `devices`.
- **Authentication:** browsers use their session cookie (HttpOnly, Secure, SameSite=Strict) plus an anti-forgery header. Agents, the CLI and apps use bearer tokens. Once the admin password exists, only four things answer before sign-in: signing in, and the recovery (`GET /system/recovery`, whose `status.open` says whether the device asking is alone with the box soon after it booted, and `POST /system/recovery/factory-reset` and `POST /system/recovery/restore`, refused with `422` `not_alone` unless it is). A sign-in from the device the recovery is open to moves it into Home, as a revision by the account that signed in. See Regaining access in [`first-boot.md`](first-boot.md).
- **Errors per request:** "not allowed for a manager", "would cut your own access", "changed since your preview" and the like map onto HTTP status codes.

## Applying changes

- **A single write applies at once.** It returns the new `spec`. `status` shows applying, applied or failed, and the socket pushes the outcome. A single write is a changeset with one operation.
- **A changeset** applies several operations at once, all or nothing. It can be **previewed** first: a dry run that returns the diff and warnings such as "this cuts your own management access". This is how agents plan before they act. There are no drafts kept on the appliance.
- **A risky change** reverts after 90 seconds unless a client confirms it from a connection made under the new state. A change is risky when its preview says it may cut the caller's management access, or when it touches the WAN, ports, a group's management access, adoption, or a rollback.
  - Any client may confirm, not only the one that made the change: what the window guards against is an appliance nobody can manage any more (soft-bricked), so it is enough that some device still reaches the management (the owner's call). A client confirms by itself as soon as it reaches the appliance under the new state: every signed-in page of the web UI does so with a new connection of its own. An agent does so with its next MCP request from the same computer; the appliance's own MCP server can't, because reaching itself proves nothing.
  - If nobody confirms, the change reverts, every client hears it on the socket, and the revert is a revision of its own. The appliance also keeps a **revert notice** of it, what the window held and when it reverted, until a client dismisses it (`GET` and `DELETE /changesets/reverted`, and the live topic `revert_notice`), so a client that connects later still shows it, after a restart too. Dismissing it needs a session once the admin password exists, as every request does.
- **Changes made while a confirm window is open join it**, whoever makes them, and each restarts the 90 seconds. They are confirmed or reverted together, all or none, and every client shows a warning banner meanwhile. Nothing is refused for being made during the window. A change that arrives once the deadline has passed by the appliance's clock, before the appliance has reverted the window, is too late to join: the window reverts then, and the change is refused, since it was made on top of what reverted.
- **Two people at once:** a previewed changeset carries the revision it was previewed against, and applying it is refused if anything it touches has changed since. Single writes are last-write-wins per field, and every other client sees the result within a second.
- **The lockout rules** from the map (nobody can pause or move the device they are using, nobody can pause their own group) are refusals with a clear error. The API knows which device a request comes from by its source address. Settled by [#55](https://github.com/aquamoth/wrenway/issues/55):
  - A move of the caller's device into an access group where it would no longer reach the management (no management access, or paused) is refused, and so is pausing it or the group it is in, from a single write or a changeset (and its preview) alike, and before Activate too (the device driving setup would be cut off from Activate on). The refusal is `422` with the code `cuts_your_own_access` and a message for people ("\"tablet\" is the device you are using: pausing it would cut you off, so you can't pause it."). A client can tell these refusals beforehand from what the API already says (the device's `status.this_device` and `spec.paused`, and each group's `spec.management` and `spec.paused`), so the web UI grays out the controls they rule out, with the same words as their tooltip, rather than offering them.
  - A move of the caller's device into a group that keeps its management access is allowed, as a risky change: the client confirms it once it reaches the appliance again (a group's own network may give the device a new address). The owner's call: refusing every move of one's own device is too restrictive.
  - A rollback is never refused by them, even when it moves or pauses the caller's own device: it returns to a setup that worked, and as a risky change it reverts unless confirmed. (The owner's call: a setup that worked before is worth returning to, since changes were made after it.)
  - Every other change that may cut the caller's own management access, such as turning off its group's management access, is not refused: it is risky, says so in its preview ("cuts your own management access"), and goes through the confirm window.
  - From a device the appliance can't tell (no lease has the request's address), nothing is refused for this.

## The configuration file

Settled by [PRD: the install stick](https://github.com/aquamoth/wrenway/issues/117), built in [#118](https://github.com/aquamoth/wrenway/issues/118). What it holds and where the web UI offers it: "The configuration file" in [`first-boot.md`](first-boot.md).

- **`POST /system/configuration`** takes `{"password"}`, the admin password (a wrong one is `401` `wrong_password`, as at sign-in), and answers the file as an attachment (`application/octet-stream`, `Content-Disposition` with its name).
- **`POST /system/restore`** is a form (`multipart/form-data`): `file`, `password`, and when needed `file_password` and `another_box`. Before the admin password is saved anyone may call it, and `password` is the file's. Once it is, the caller is signed in and `password` is the admin password (`401` `wrong_password`); it opens the file too unless the file was downloaded with another, which is `422` `file_password_needed` until `file_password` comes (`401` `wrong_file_password` when that is wrong). **`POST /system/recovery/restore`** is the same before sign-in, with the file's password, and only from the device the recovery is open to (`422` `not_alone`).
- Either refuses a file that isn't a whole configuration file (`422` `not_a_configuration`), one made by a newer Wrenway (`422` `too_new`), and, before anything changes, one made on another box (`409` `another_box`, "This configuration comes from another box (Example Box, 2 ports): ports and devices may not match.", naming the model and the number of ports the file records for its box), which goes on once sent again with `another_box` set to `true`. They take up to 256 MiB.
- Once the admin password is saved, a wrong admin password is `401` `wrong_password`, "Incorrect admin password." (as at sign-in), and a wrong file password `wrong_file_password`, "Incorrect file password." (`wrong_password` with the same words where only the file's password is asked).
- `201` on a router with History (activated): the file's state becomes the revision "Restored a configuration", answered with the confirm window it opens or joins, as a rollback is ([#126](https://github.com/aquamoth/wrenway/issues/126)). The router keeps its History, sessions, certificate and what it observed, and goes on serving; unless a client confirms the window, it reverts as any change does.
- `202` on a router without History yet: the core exits and starts again on the whole file, without a reboot, and keeps it at once: no confirm window, nothing pending in History, whether the file has History or not ([#132](https://github.com/aquamoth/wrenway/issues/132)). Either way the router keeps its own certificate: a file holds none, and one in a file made before that is ignored ([#130](https://github.com/aquamoth/wrenway/issues/130)).
- **No job**: a restore takes a second of scrypt and answers; what may follow is the core starting again, which no job outlives.

## Installing onto the box's disk

Built in [#121](https://github.com/aquamoth/wrenway/issues/121), from [PRD: the install stick](https://github.com/aquamoth/wrenway/issues/117). Where the web UI offers it: "Install on this box" in [`first-boot.md`](first-boot.md).

- **`GET /system`** answers `live`, and while the box runs live, `disks`: each disk an install may use, `{"id", "name", "technical"}`, named as people tell them apart (the model and the size as printed on disks, "first slot" and "second slot" for two alike, by their places on the board; the device's path, bus position and serial apart, for a tooltip). Never the stick, a USB disk, or one under 8 GB. Empty otherwise.
- **`POST /system/install`** is a form (`multipart/form-data`, as a restore is): `disk`, and `password`, the admin password once it exists (`401` `wrong_password`). With a configuration file (`file`, and `file_password` and `another_box` as a restore takes them; [#122](https://github.com/aquamoth/wrenway/issues/122)), the installed router starts from the file instead of what the live one has: the file opens as `POST /system/restore` opens it (before the admin password exists, `password` is the file's), and is refused with the same codes, before anything is erased. It answers `202` with a job (`kind: install`), whose `phase` goes `erasing`, `copying`, `finishing`, then `remove_stick`, and `progress` 1 to 4 of 4. Refused with `409` `not_live` on a box installed already, `409` `installing` while one runs, and `422` `no_such_disk` for a disk not offered.
- **It carries everything** the router has, or the file brought: the core writes its snapshot (the store, or the file's, and the live router's certificate and key, since a file holds none) next to its store, marked as carried, and the HAL puts it on the new `/var`, where the installed core puts it in place at its first start. It is no restore: no confirm window, and no revision. A wizard still at its first page, the welcome, is carried on to the check, since installing was the welcome's choice; the live router stays where it is.
- **The job ends** done once the stick is out and the box restarts (the HAL goes away), or failed with `error`, the router going on live. The live core never sees the end on a real box: it stops with the box, and the installed core's jobs start afresh. Should it see the end, as in the simulator, whose box keeps its core, it leaves what it carried in place and exits with 4, so it starts again as the installed box's core does.

## Undoing changes

- **Every applied change becomes a revision:** the whole state anyone set, configuration, daily state and accounts and agent grants alike, with when, who (the account, plus web, agent or CLI) and a summary.
- **Not in a revision:** sessions, which are just who is signed in right now, and anything the appliance only observes. Otherwise a rollback past your own sign-in would sign you out, so you couldn't confirm it.
- **Rollback** returns the appliance to an earlier revision, exactly as it was then. Only an owner can roll back. It is a risky change, so it goes through the confirm window. It is itself a new revision, so it can be undone. "Undo the last change" is a rollback to the revision before it.
- **History starts at Activate**, which creates revision 1. The wizard's steps before it are saved but are not revisions, so a rollback never leaves the appliance un-activated; going back to first boot is the factory reset.
- **How many are kept** is limited only by the storage set aside for them on each platform, not by age.
- **The list of revisions is the activity log.** There is no separate audit log.
- Time-based effects need no special care. An override restored from an earlier revision that has already ended is simply over, and schedule blocks are computed, never stored.

## Versioning

- The major version is in the path: `/api/v1`. Within a version, changes are only additive.
- The OpenAPI document, generated from the Rust code, is served at `/api/v1/openapi.json`.
- A breaking change gets `/api/v2`, served alongside v1 for a deprecation period.
- The web UI and the MCP server ship in the same image, so they never lag. The rule protects scripts, third-party clients and the later native apps.
- Plugin routes sit under `/api/v1/plugins/<plugin>/…`. How a plugin versions its own routes is left to the plugin work.

## Left open elsewhere on the map

- Automatic backups, and identity beyond the root account (household members' enrolment, more roles, agent grants' scopes and expiry). The inventory leaves room for both.
- How the MCP server presents this API to agents: tool grain, and how preview and confirm become MCP tools.
- What the core asks of the HAL to apply, verify and revert a change is in [`docs/design/hal.md`](hal.md).
