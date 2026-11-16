# Development

How to build, run and test Wrenway on your own computer, with no hardware and no VM. Everything here runs on Linux; Windows comes later. The design behind it is in [`blueprint.md`](blueprint.md) and [`design/`](design/); the words are in [`CONTEXT.md`](../CONTEXT.md).

## What is where

| Path | What it is |
| --- | --- |
| `crates/hal` | `wrenway-hal`: the HAL contract. The area types, the `Hal` trait, the Varlink socket between the core and a HAL (`VarlinkHal` for the core, `HalServer` for a HAL program), and the mock HAL (feature `mock`). |
| `crates/core` | `wrenway-core`: the core, a library and the `wrenway-core` program. One module per part: `state`, `derive`, `resources` (each resource as clients see it), `store` (the current state, the revisions, the sessions, the observations), `engine`, `hal_link`, `wan_pick` (which port is the WAN), `credentials` (password and session hashes), `api` (with who may call it), and `web` (HTTPS with the appliance's certificate, the doorway, the built web UI). |
| `crates/simulator` | `wrenway-simulator`: the hardware simulator, the `wrenway-sim` program. Development only, never in an image. |
| `web` | The web UI: React, Vite, Tailwind and pnpm. `src/api/` holds the generated client and the live hook, `src/setup/` the first-boot wizard with one folder per step, `src/signin/` the sign-in page, `src/daily/` the daily view's frame (its tab bar and its bottom sheets), `src/pages/` one folder per tab of the daily view, `src/devices/` and `src/groups/` the rows and sheets of devices and access groups that several tabs show, `src/ui/` the shared controls, `e2e/` the Playwright tests. |
| `xtask` | The test runner: `cargo xtask test`. |

## Once, on a new computer

You need Rust (stable, through rustup), Node 22 or later and pnpm. Then, from the repository root:

```sh
pnpm --dir web install
pnpm --dir web exec playwright install chromium
```

`varlinkctl` (part of systemd) is handy for talking to the sockets by hand, but nothing needs it.

## Run it

Two terminals, from the repository root, and a third for hot reload. The order doesn't matter, except that the core must have started once before the first `pnpm --dir web dev` (it makes the certificate the dev server uses). The core waits for a HAL, and the web UI reconnects to the core.

```sh
cargo run -p wrenway-simulator     # 1. the hardware simulator, on the HAL's socket
cargo run -p wrenway-core          # 2. the core: https://localhost:8443, the built web UI and the REST API
pnpm --dir web dev                 # 3. or the web UI with hot reload: https://localhost:5173
```

- **The core serves HTTPS** on `127.0.0.1:8443`: the web UI, the REST API and the WebSocket at `/api/v1/events`, as an image will. It serves the built web UI from `web/dist`, so build it once, and again after changing it: `pnpm --dir web build`. (`--ui DIR` names another directory; the core warns at start when there is no `index.html` in it.)
- **Plain HTTP** on `127.0.0.1:8080` answers every request, whatever its host or path, with the doorway: the page that warns about the certificate warning and moves the browser on to `https://router.local`. On your computer that name doesn't reach the core, so open `https://localhost:8443` directly, as a browser that arrives over HTTPS does. To follow the doorway's Continue too, start a browser that maps the name to your computer, as the tests do: `google-chrome --user-data-dir=$(mktemp -d) --host-resolver-rules="MAP router.local 127.0.0.1" http://localhost:8080`.
- **The certificate** is made on the core's first start and kept next to the store, as `certificate.pem` and `private-key.pem`. Your browser warns about it the first time, as it will on the appliance: accept it. It stays the same across restarts, so you accept it once per browser. To see its fingerprint: `openssl x509 -in ~/.local/state/wrenway/certificate.pem -noout -fingerprint -sha256`.
- **The Vite dev server** serves HTTPS with the core's own certificate and key, read from next to the core's store, so the browser sees the same certificate. It forwards `/api`, the WebSocket included, to the core at `https://127.0.0.1:8443`, trusting only that certificate. For a core elsewhere, name it and its store: `WRENWAY_CORE=https://127.0.0.1:9443 WRENWAY_DB=/path/to/its/store.sqlite pnpm --dir web dev`.
- Open the web UI at phone width (the browser's device mode). `pnpm --dir web dev --host` lets a phone on your network open it too; it warns about the certificate, which doesn't name your computer's address.
- **First boot** opens at `/`: the wizard, at the step the core keeps.
  1. **The check page** comes first, on a fresh appliance: is there internet, and which port is the WAN. It follows the simulator live: `wrenway-sim upstream 2 --internet` (see below) turns it green, and its WAN row sets the WAN by hand. It needs no password. Next goes on; with no internet, the button says "Continue without internet".
  2. **The admin password**: Next saves the suggestion, which signs that browser in. From then on the API needs a session: any other browser gets the sign-in page, which takes the password.
  3. **Your devices**: every device that asked for an address, live, each in Untrusted until moved. `wrenway-sim lease 02:00:00:00:00:01 --hostname tablet` (see below) adds one while you watch. A row opens the device's sheet: rename it in place, and tap Home, Visitors, Untrusted or Black hole to move it. Each change is saved at once. Nothing is routed before Activate, so `wrenway-sim show` still has every device in `reachability.black_hole`.
  4. **Ready**: whether there is internet, and the admin password, then the green **Activate**. It needs only the password: no internet, no WAN. Back and Forward move between the steps, and a reload or a restart of the core resumes at the same one.

  **Activate** ends first boot, once and for good. From then on `wrenway-sim show` has each device in its access group under `reachability.groups` (Home, Visitors, Untrusted), with only the Black hole's in `reachability.black_hole`, and each device in Untrusted under `rate_limits` too, its throttle; the WAN stays on the port it was on, and a lease on another port no longer moves it (with no WAN at Activate, none appears by itself); and revision 1 starts the appliance's history. Every browser leaves the wizard for the daily view. A browser still on the wizard leaves it at its next move or reload. To see first boot again, start over as a fresh appliance (below).
- **The daily view** is what an activated appliance opens on: four tabs, Home, Family, Network and Devices, with the tab in the address (`/#family`), so a reload stays on it. Everything on them is live.
  - **Home** counts the devices and how many are online, and names the ones in Untrusted while there are any; that card opens Untrusted.
  - **Family** has a card for each access group but the Black hole, with how many devices it has. A card opens the group's sheet: its name, renamed in place (Visitors and Untrusted keep theirs), and its devices.
  - **Network** is empty until its own slice.
  - **Devices** lists every device with its group's pill and whether it is online. A row opens the device's sheet, where it is renamed in place and moved to another access group: tap Home, Visitors, Untrusted or Black hole, as on the Devices step. Out of Untrusted, that is promoting it.

  Try it: `wrenway-sim lease 02:00:00:00:00:01 --hostname tablet` adds a device, online, in Untrusted; `wrenway-sim leave 02:00:00:00:00:01` takes it off the network, and every open page shows it offline; the same `lease` brings it back. A sheet opened from another (a device from its group) slides up over it. Open the tablet from Home's Untrusted card and tap Home: every open page has it in Home at once, and `wrenway-sim show` has it in Home under `reachability.groups` and no longer under `rate_limits`. Each rename and move after Activate is saved as a revision too.
- The store is `~/.local/state/wrenway/store.sqlite` (`$XDG_STATE_HOME/wrenway/` if that is set). **To start over as a fresh appliance**, stop the core and delete the directory's files: the store (the password, the sessions, the wizard's place, the activation and every revision with it) and the certificate. A new certificate means accepting it again. To keep the certificate, delete only `store.sqlite`; a browser still holding an old session cookie is then simply not signed in.
- **Calling the API by hand** once the password is saved: sign in, keep the cookie, and send the anti-forgery header with every write. With `curl`, trusting only the appliance's certificate:

  ```sh
  cert=~/.local/state/wrenway/certificate.pem
  curl --cacert $cert -c cookies -H 'Wrenway-Anti-Forgery: 1' -H 'Content-Type: application/json' \
    -d '{"password":"THE-PASSWORD"}' https://localhost:8443/api/v1/accounts/root/sessions
  curl --cacert $cert -b cookies https://localhost:8443/api/v1/devices
  curl --cacert $cert -b cookies -H 'Wrenway-Anti-Forgery: 1' -X POST https://localhost:8443/api/v1/setup/activate
  ```

  The last one is Activate, as the Ready page's button: it answers with revision 1.
- The sockets are `$XDG_RUNTIME_DIR/wrenway/hal.sock` (the HAL's) and `$XDG_RUNTIME_DIR/wrenway/simulator.sock` (the simulator's control socket). A socket path must be shorter than 108 bytes.
- To run a second set side by side, give each program its own paths and ports: `wrenway-core --db FILE --hal SOCKET --https ADDRESS --http ADDRESS`, `wrenway-sim --socket SOCKET --control SOCKET`. A `--db` in another directory gives that core a certificate of its own. `--help` on each lists the options.

The core exits with 0 when stopped (Ctrl-C or SIGTERM), 1 when it can't start (the store, the certificate, a port), 2 when its command line is wrong, and 3 when it refuses the HAL because the HAL speaks another contract version.

## The hardware simulator's command line

With the simulator running, from another terminal:

```sh
cargo run -q -p wrenway-simulator -- lease 02:00:00:00:00:01 --hostname tablet   # a device asks for an address
cargo run -q -p wrenway-simulator -- leave 02:00:00:00:00:01                     # it leaves the network
cargo run -q -p wrenway-simulator -- upstream 2                                  # a cable to the modem in port 2
cargo run -q -p wrenway-simulator -- internet 2 up                               # the modem's line comes up
cargo run -q -p wrenway-simulator -- upstream 3                                  # an old router on port 3 hands out addresses too
cargo run -q -p wrenway-simulator -- show                                        # what the core handed each area
```

| Command | What it does |
| --- | --- |
| `wrenway-sim` or `wrenway-sim run` | Runs the simulator: a box with four ports, 1 to 4, which its handshake names. It prints each desired state the core hands it, and each observation it reports. |
| `wrenway-sim run --contract-version N` | Answers the handshake with contract version N, to see a core refuse a HAL it doesn't support. |
| `wrenway-sim lease HARDWARE_ADDRESS [--hostname NAME]` | A device asks for an address (DHCPv4) and gets a lease, which the simulator reports to the core. A device that asks is on the network, so the simulator reports it online too (once, while it stays). It prints the lease as JSON. Each device gets an address of its own, from `192.0.2.100` up. |
| `wrenway-sim leave HARDWARE_ADDRESS` | A device leaves the network: the simulator reports it offline. It keeps its lease, as a real device does, and comes back online with `lease`. Refused (`NoSuchDevice`) for an address that never asked for one. It prints what it reported as JSON. |
| `wrenway-sim upstream PORT [--internet]` | A cable to a router that hands out addresses goes into port PORT (1 to 4), and its DHCP server gives the appliance a lease. It is the modem, a router upstream, or an old router left on the LAN side: to the appliance they look the same, and the one that isn't the WAN is named on the check page as another router. Port N gets `198.51.100.(100 + N)` with the gateway `198.51.100.1`. With `--internet`, the internet comes through it at once. It prints what the port sees upstream as JSON, as the next two do, with the simulator's times: when the lease was `obtained`, and when it first `reached_internet`. |
| `wrenway-sim unplug PORT` | The cable on port PORT is pulled: its upstream and its lease are gone. |
| `wrenway-sim internet PORT up\|down` | The internet beyond port PORT's upstream comes up or goes down. Refused (`NoUpstream`) when nothing is upstream on that port. |
| `wrenway-sim show` | Prints, as JSON, the desired state the core last handed each area (`null` when it hasn't yet). `networks.wan` is the WAN port, as the core picked it or the owner set it by hand. `dhcp.ports` are the ports the appliance's DHCP server hands out addresses on: every port but the WAN and those where another router hands out addresses. `reachability.groups` are the access groups that route (Home, Visitors, Untrusted), each with its `devices` and what they may reach: the groups in `reaches`, the `internet`, the `management`. Until Activate the groups are empty and every device is in `reachability.black_hole`; from Activate on each device is in its group, and only the Black hole's stay black-holed. `rate_limits.groups` are the access groups whose devices are throttled, so far only Untrusted, each with its `devices` and how fast each of them may go (`download_kbps` and `upload_kbps`, in kilobits per second: a megabit each way). Its devices are placed as in `reachability`: nobody until Activate, then every device in Untrusted. |

After a `cargo build`, `target/debug/wrenway-sim` is the same program without cargo in front. Every subcommand exits with 0 when it worked, 1 when it didn't (the reason is on stderr), and 2 when its command line is wrong. A core that connects to the simulator later still hears every lease handed out so far, which devices are online now, and what each port sees upstream now, with those times, so it picks the same WAN again.

The subcommands are thin clients of the control socket, so an agent can call it directly with any Varlink client:

```sh
varlinkctl call "unix:$XDG_RUNTIME_DIR/wrenway/simulator.sock" org.wrenway.simulator.Devices.Lease '{"hardware_address":"02:00:00:00:00:01","hostname":"tablet"}'
varlinkctl call "unix:$XDG_RUNTIME_DIR/wrenway/simulator.sock" org.wrenway.simulator.Ports.Upstream '{"port":2,"internet":true}'
varlinkctl introspect "unix:$XDG_RUNTIME_DIR/wrenway/simulator.sock" org.wrenway.simulator.Devices
varlinkctl introspect "unix:$XDG_RUNTIME_DIR/wrenway/hal.sock" org.wrenway.hal.Reachability
```

## The REST API and the generated client

The OpenAPI document is generated from the Rust code (`utoipa`, next to each handler) and served by the core at `/api/v1/openapi.json`. The web UI's types and client are generated from it. After changing the API in Rust:

```sh
pnpm --dir web gen:api
```

It writes `web/src/api/openapi.json` and `web/src/api/schema.d.ts`; commit both. Never edit them by hand. When they are out of date, the Rust test `the_web_uis_copy_of_the_openapi_document_is_up_to_date` and `pnpm --dir web check:api` fail.

## Tests

Every test command exits with 0 only when everything passed, and leaves its results in `test-results/` (ignored by git).

| Command | What it runs | Results |
| --- | --- | --- |
| `cargo xtask test` | Every suite below, in order | `test-results/summary.json` (which suites passed), and each suite's log |
| `cargo xtask test lint` | `cargo fmt --check`, and clippy with warnings as errors | `test-results/lint.log` |
| `cargo xtask test rust` | `cargo test --workspace`: unit tests with the mock HAL, store tests on in-memory SQLite, socket tests, API tests, web server tests over HTTPS | `test-results/rust.log` |
| `cargo xtask test web` | `pnpm install`, `check:api`, `typecheck` and `build` of the web UI | `test-results/web.log` |
| `cargo xtask test e2e` | Playwright at phone width against the real core on the hardware simulator, serving the built web UI over HTTPS | `test-results/e2e.log`, and `test-results/e2e/`: `junit.xml`, `report/` (open `index.html`), `artifacts/` (each test's core and simulator logs, store and certificate, and a trace when it failed) |

Several suites at once: `cargo xtask test lint rust`.

While working, run single tests directly. These print to the terminal only (Playwright still writes `test-results/e2e/`); use the `cargo xtask test` commands above when you need the results on disk:

```sh
cargo test -p wrenway-core engine                    # tests whose name contains "engine"
cargo test -p wrenway-core --test api devices        # the API tests of one resource
cargo test -p wrenway-core --test web doorway        # the web server's tests of one concern
pnpm --dir web typecheck
pnpm --dir web test:e2e e2e/devices.spec.ts          # builds the Rust programs and the web UI first
```

`pnpm --dir web test:e2e` builds the core, the simulator and the web UI (into `web/dist`), and gives each test a fresh simulator and core of its own, on free ports and temporary sockets, so several checkouts can run it at the same time. The core serves the built web UI over HTTPS with a certificate of its own. A test opens pages with `testbed.phone()`, whose browser trusts that certificate by its pinned key and reaches the core as `router.local`, and calls the REST API with `testbed.get()` and `testbed.request()`, which trust only that certificate. A fresh testbed has no admin password, so nothing needs a session. **To be signed in**, a test saves the password with `testbed.savePassword()` (the testbed's own requests then carry the session it gave) and opens `testbed.phone({ signedIn: true })`, a browser with a session of its own; `testbed.phone()` is always a browser that never signed in. When a page saved the password instead, `testbed.signIn()` signs the testbed's requests in with it (the page must have saved `PASSWORD`). **To start from an activated appliance**, in daily use, a test calls `testbed.activate()` (which saves the password first when nothing has) and opens `testbed.phone({ signedIn: true })`: the page opens on the daily view, on its Home tab. **With devices in groups**: `await testbed.device('02:00:00:00:00:01', 'tablet', 'home')` has a device ask the simulator for an address (it is online then), waits for the core to list it, moves it to that group (left out: it stays in Untrusted) and gives its id; it needs a session, so call it after `activate()`. In the Rust API tests, `TestCore::signed_in()` is a core whose password is saved, its client holding that session, and `TestCore::activated()` one that is activated too; `core.report_lease(mac, hostname)` reports a device and gives it as the API lists it, and `core.patch(...)` moves it; `core.anonymous()` is another browser with none, and `TestCore::start_on(file)` puts the store in a file, so a test can restart the core on it. In the engine's own tests, `engine.activate(by)` activates with the mock HAL, and `activated_with_a_tablet()` is an activated engine with one device in Untrusted. Playwright's own `page` and `request` fixtures trust neither, and plain HTTP only ever gives the doorway. `e2e/dev-server.spec.ts` runs the Vite dev server against a test's core, so hot reload keeps working.

## Conventions this build set

Later slices follow these, so the parts keep fitting together.

**Where things go**

- A REST resource is a file in `crates/core/src/api/`, with its handlers and a `routes()` merged in `api/mod.rs`. Its type, as clients see it, is in `resources/`; what people set is in `state/`; how its `status` is worked out is in `derive/`. Its tests are a module in `crates/core/tests/api/`.
- A live topic is a variant of `Topic` and `ServerMessage` in `api/events.rs`, a variant of `Changed` in the engine for the item as it is after a change, and one line for it in each of `snapshot` and `relevant`. Every topic sends `snapshot` (all items) first and then `changed` (one item as it is now), so the web UI's one hook, `useLive(topic)`, serves them all. The topics so far: `devices`, `groups` and `wans`.
- A HAL area is a file in `crates/hal/src/areas/`, a method `apply_<area>` on `Hal`, an interface in `crates/hal/src/varlink/server/`, a call in `varlink/client.rs`, and a `Call` in the mock. Its desired state is worked out in `crates/core/src/derive/<area>.rs` and added to `Desired`. The simulator records it in `world.rs` and shows it in `Areas`.
- A simulator command is a method on an interface in `crates/simulator/src/control/` (one file per group of commands) and a subcommand in its `main.rs`. It gains a command only when a test needs it.
- A tab of the daily view is a folder in `web/src/pages/` with its page, which gets `TabProps` (`go(tab)` shows another tab), its id in `TabId` (`web/src/daily/tab.ts`), and an entry in `TABS` in `web/src/daily/Daily.tsx`. Each tab's page is made of small components, one per card or section, in the order it shows them: something new on a tab is a component of its own, in a file of its own, and one line in that list (a new section of the Family tab, such as the schedules, goes under the groups; a card or tile on Home, beside the others, in `pages/home/`). A tab with nothing yet still exists, showing only its title.
- **Bottom sheets in the daily view** are opened with `useOpenSheet()` (`web/src/daily/sheets.tsx`), handing over how to draw one: `openSheet((sheet) => <GroupSheet id={id} {...sheet} />)`. A sheet component takes `SheetProps` and the id of its item, reads the item live by that id, and puts a `<BottomSheet>` around its content. Sheets stack: a device opened from its group's sheet slides up over it, and Esc dismisses only the top one. A new kind of sheet needs no registry: a component, opened where it is needed.
- **Devices and access groups in the web UI** have their shared parts in `web/src/devices/` and `web/src/groups/`, used by every tab and by the wizard where they fit: `DeviceRow` (name, online or offline in its status line, the group's pill where a list mixes groups, chevron), `DeviceList` (rows in a card, or a line while there are none), `DeviceSheet`, `GroupChooser` (the access group a device is in, one choice per group, which moves it at once: on the daily view's device sheet and the Devices step's), `GroupSheet`, `GroupPill`, `AccessLine` (a group's `status.access` as a dot and words, one entry per kind in `ACCESS`, so a new kind fails the build until it has one), `useGroups()`/`useGroup(id)` (the live groups), and `lookOf(id)` (how a built-in group looks: its icon, its pill colour, and the words its sheet and its devices' sheets say about it). A sheet is made of small components (head, notice, details or devices), in order: **a control for a device or a group** (a pause button, a move) goes in its sheet under the head; a group's card on the Family tab (`pages/family/GroupCard.tsx`) has room right of its name for one, which sits above the card's stretched button with `relative z-10`.
- **A spec field for a device or a group** (such as `paused`): add it to `DeviceSpec` or `GroupSpec` in `crates/core/src/state/` with `#[serde(default)]`, and to its `…SpecPatch` with what may be set; `apply_to` checks it. The engine's `update_device`/`update_group` save it the one way every change is saved (below) and announce the item, so the live subscription carries it with no more work. What it changes at the HAL is worked out in `derive/` (a group's devices' reachability is `derive/reachability.rs`, their throttle `derive/rate_limits.rs`; a new area is a new HAL area, above), and the engine hands the HAL every area that changed. What the appliance works out from it goes in the item's `status`, in `derive/groups.rs` or `derive/devices.rs` (a group's `access`: free so far, with paused or limited to come). Then `pnpm --dir web gen:api`, and the web UI reads it from the generated types.
- A step of the first-boot wizard is a variant of `Step` in `crates/core/src/state/setup.rs`, in the wizard's order (the first is where a fresh appliance starts), and a folder in `web/src/setup/` with its entry, in the same order, in `STEPS` in `setup/Wizard.tsx`; the web UI's build fails while a step has no page. A step's page gets `StepProps`, puts its buttons in the wizard's action bar with `<StepActions>`, and calls `next()` once its work is saved. The last step, Ready, ends the wizard with Activate and then calls `refresh()`, which asks the core where setup is, so the app leaves the wizard for the daily view. The steps so far: check, password, devices, ready. Steps after the admin password need it saved; the core refuses the wizard's place there before.
- An access group is named by its id, a string of the appliance's own (`GroupId` in `crates/core/src/state/groups.rs`): `home`, `visitors`, `untrusted` and `black_hole` for the four built in, which `GroupId::built_in()` lists in the order they are offered. A device points at its group by that id, in `spec.group`; a device nobody moved is in `untrusted`. A move to a group that doesn't exist is refused (422 `no_such_group`). The `groups` resource serves them (`/api/v1/groups`, and the `groups` live topic): a group's `spec` is its name, kept in `State.groups` once someone changed it (a built-in group nobody changed has its default spec, `GroupId::default_spec()`), and its `status` says it is `built_in` (it can't be deleted: `DELETE` answers 422 `built_in`), whether it is `fixed` (Visitors and Untrusted keep their names, as `CONTEXT.md` has it: a new name is refused with 422 `fixed_group`, and their own name is taken, so a client may send a whole spec back; Home's and the Black hole's names can change), and its `access` (`free` so far). The web UI takes every group's name from it, the wizard's Devices step included; only how each built-in group looks (its icon, its pill colour and the words its sheets say about it) is the web UI's own, in `web/src/groups/look.ts`, and three of its choices go by id: the Family tab leaves out `black_hole`, whose devices are off the network for good (so does Home's count of devices), and Home's amber card is `untrusted`'s. What each group's devices may reach once the appliance is activated is `GroupId::reach()`: Home reaches its own devices, the management and the internet; Visitors and Untrusted reach only the internet; the Black hole reaches nothing, and neither does a group that doesn't exist. `derive/reachability.rs` turns that into the reachability area. How fast each of a group's devices may use the internet is `GroupId::rate_limit()`: only Untrusted is limited, to its throttle of a megabit each way, and `derive/rate_limits.rs` turns that into the rate limits area, which places devices as reachability does, so a device moved out of Untrusted loses the throttle at once. Every access group shares the one LAN network so far, so a device's group changes nothing in the networks and DHCP areas; they will place it once access groups get networks of their own (a VLAN or subnet each).
- The web server is `crates/core/src/web/`: what HTTPS serves (the API's router, then the built web UI's files), the doorway, and the certificate. Its tests are a module in `crates/core/tests/web/`.

**Rules**

- The core never reads the time from its OS: it asks the HAL (`Hal::now`). Clippy refuses `SystemTime::now`, `jiff::Timestamp::now` and `jiff::Zoned::now` in the core (`crates/core/clippy.toml`), and SQL never uses SQLite's own clock. For the same reason the core's log lines carry no time; a service manager such as journald stamps them.
- A resource is `{ "id", "spec", "status" }`; one there is only one of, such as `setup`, is `{ "spec", "status" }` at its own path, and one nobody sets, such as a revision, is `{ "id", "status" }`. A collection is `{ "items": [...] }`. JSON fields are `snake_case`. A `PATCH` takes the fields of `spec` that clients may change so far, and refuses any other field. A refusal is `{ "code", "message" }`, with 404 when the thing doesn't exist, 422 when the change can't be made, 409 when what it would create exists already, 401 without a session (`not_signed_in`) or with a wrong password, and 403 for a write without the anti-forgery header.
- Who may call the API is decided in one place, `crates/core/src/api/session.rs`, a layer on every API route: every write carries the `Wrenway-Anti-Forgery` header, and once the admin password exists every request and WebSocket needs the session cookie, except what setup must answer before sign-in, listed in `BEFORE_SIGN_IN` (so far only signing in). A new route is guarded without doing anything; one that must answer before sign-in goes on that list. A live subscription checks again before each message it sends, so a socket opened before the password existed is closed (1008) once it exists, and the web UI's live hook opens a new one with the cookie. The web UI's client sends the header with every request.
- Passwords are kept only as Argon2id hashes, and session tokens only as SHA-256 hashes (`crates/core/src/credentials.rs`). Hashing a password takes tens of milliseconds and 19 MiB, so it runs on `spawn_blocking`, at most two at once (signing in needs no session, so this keeps anyone from running the appliance out of memory); the workspace builds Argon2 optimised even in debug builds, so tests sign in as fast as the appliance does. A session has no end of its own yet; when one gets a time limit, the time comes from the HAL's clock.
- What people set is intent, and goes in the state document in the store, so it survives a restart: a device's name and access group, an access group's name, the WAN port set by hand, whether the appliance is activated. What the HAL reports as it is *now*, such as which ports the box has (named in its handshake) and what each port sees upstream, is live state: the engine keeps it in memory for one HAL connection and forgets it when a HAL connects or goes away, so a check runs again after a restart of the core or the HAL. While no HAL is connected, nobody knows it, and the resource says so (`wans` has `status.checking`) rather than showing it empty. Which devices are on the network is live state too (`Online` in `observations.rs`): the HAL reports each device coming and going as a presence observation, and first, when it connects, every device it sees now; a lease alone doesn't make a device online, since a device keeps its lease long after it leaves. A device's `status.online` is false while no HAL is connected, since then the appliance sees nothing. Only what needs history, such as when a device was first seen, goes in the store.
- **Activate and revisions.** `State.activated` says whether first boot is over; Activate (`Engine::activate`, `POST /api/v1/setup/activate`) sets it once, writes the WAN it picked into `State.wan_port` so it stays put, and saves that state as revision 1. History starts there: nothing saved before Activate is a revision, and the wizard refuses to move after it (422 `activated`). Derivation reads `activated` from the state, so a restart, or a rollback to any revision, keeps the appliance activated. **From Activate on, every change people make is a revision**, through one path in the engine. Under the connection lock, a change is first checked and worked out from the current state: one that can't be made is refused, and one that changes nothing is answered as it is, saving nothing, without the HAL. Then `Engine::commit(conn, by, state, summary)` saves it: before Activate as the current state alone; from Activate on with `Store::save_revision` too, which keeps the current state and its revision, the whole state as JSON, in one transaction, stamped with the time by the HAL's clock and who made it, and the summary of what changed (`Renamed device "tablet" to "Kitchen tablet"`: `DeviceSpec::summary_since(before, group)` and `GroupSpec::summary_since(before)`; the WAN's and the password's are written where they are changed). From Activate on a change is refused with 401 `not_signed_in` from nobody, and with 422 `no_hal` while no HAL is connected, since then there is no clock to stamp it with. Renames, moves, the WAN set by hand and a new password all go this way; a new kind of change takes `by: Option<Author>`, checks and works out the new state, says what changed, and calls `commit`, then `saved` to hand the HAL what follows and announce the item. Who made it is an `Author`: the account, and the kind of client (`web`, `agent` or `cli`). The session guard puts the signed-in caller's `Author` on each request, as an extension, for a handler to pass on (`by: Option<Extension<Author>>`, see `api/session.rs`). Revisions are listed by `Engine::revisions()`; the API's list comes with its own slice.
- Times come from the HAL's clock either way. A report of a lasting fact carries the HAL's own times (an upstream lease says when it was obtained and when it first reached the internet), so a core that hears it again after a restart decides the same. A device's lease is stamped with `Hal::now` as it arrives.
- Adding a HAL area or a call, or changing what an area or an observation carries, breaks a HAL built against the old contract: raise `CONTRACT_VERSION` in `crates/hal/src/lib.rs` (6 since the rate limits area), so the core refuses it at the handshake instead of failing on the first call.
- The store's schema changes only by a new file in `crates/core/src/store/migrations/`, added at the end of `MIGRATIONS`. A new field of the state document needs `#[serde(default)]`.
- Each HAL call takes the whole desired state of one area. An observation is a struct with one optional field per kind. On types that cross the HAL's socket, comment fields with `//`, not `///` (zlink 0.9 puts field doc comments where `varlinkctl` can't parse the description).
- Clients reach the appliance over HTTPS only. Plain HTTP answers every request with the doorway, so nothing else ever goes there. The certificate stays the one the core made on its first start: the core refuses to start rather than replace a certificate whose private key is missing or doesn't match. Only a private key without its certificate is replaced, since it is left over from a first start that was cut off.
- Tests check external behaviour only: what a module returns, what the API answers, what the HAL was handed, what the page shows. Store tests run on SQLite, never a hand-written mock of it.
