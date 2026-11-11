# PROTOTYPE: the HAL's hooks in Rust

Throwaway code for [Prototype: the HAL's hooks in Rust](https://github.com/aquamoth/wrenway/issues/30). It is not production code, and it stays on the `prototype/hal-hooks` branch.

**The question.** Do the HAL's hooks, as settled so far in [Grilling: the HAL contract](https://github.com/aquamoth/wrenway/issues/16), read right as code? It uses the mechanism that [Research: swappable HAL implementations in Rust](https://github.com/aquamoth/wrenway/issues/28) recommends: one crate of hook traits, a mock HAL in-process for tests, and every other HAL as a separate program speaking Varlink (`zlink`).

Nothing touches the real OS. Where a HAL would run `nft` or write networkd files, it prints what it would do.

## The pieces, in plain terms

Think of the HAL as a DLL that the core loads, one per hardware model. Rust can't safely load a DLL built separately, so here each HAL is a **separate program**. The core talks to it through a socket file, as if the HAL were a DLL on the far end of a phone line. To swap HALs, start a different program on the same socket. The core is never rebuilt.

| Folder | What it is, in plain terms |
| --- | --- |
| `hooks/` (crate `wrenway-hal`) | The **header file** both sides build against: the hooks as Rust traits, the data each hook takes, and the interface names (`org.wrenway.hal.Firewall1`, …). `hooks/idl/` holds the same interfaces in Varlink's own language, which `varlinkctl` shows. |
| `varlink/` | The **phone line**. `serve()` puts a HAL on a socket. `VarlinkHal` is the core's handset: it looks exactly like a HAL to the core, but forwards every call over the socket. |
| `core/` (`wrenway-core`) | Just enough of the **core**: revisions, the confirm window, schedules, and keeping the HAL in step. It has a small command prompt instead of the REST API. |
| `hals/mock/` (`hal-mock`) | The **mock HAL**. It remembers what it was told and does nothing else. Tests load it straight into the core; the `hal-mock` program serves the same mock on the socket. |
| `hals/cli/` (`hal-cli`) | A HAL where **you play the hardware**: it prints each hook call and you accept or type the reply. |
| `hals/agent-relay/` (`hal-agent-relay`) | A HAL that **an agent plays**. It parks each hook call until an agent answers it on a second socket, with `Next` and `Answer`. |
| `hals/example-x86-2nic/` (`hal-example-x86-2nic`) | The HAL of a **made-up hardware model**: an x86 box with two ports, `wan0` and `lan0`. It prints the nft rules and networkd files it would write, and it takes the schedules feature over. |
| `bundles/tailscale/` | A **Tailscale-style bundle**. Its library is the core-side plugin; its program `tailscale-hal-plugin` is the HAL-side plugin, one more socket next to the HAL. |

Two words used below:

- A **primitive hook** is one *area*: networks, firewall, internet off, counters, DNS, DHCP. Each takes the area's **whole** desired state, never a change list. Every HAL has all of them.
- A **feature hook** (only schedules here) is optional. If the HAL doesn't have it, the core does the job itself with primitive hooks: its **base implementation**.

## Build once, then run

```sh
cd prototypes/hal-hooks
cargo build
cargo test        # 9 tests: the core against the mock, in-process and over a real socket
B=target/debug    # every command below uses the built programs, so nothing is rebuilt
```

Sockets go to `$XDG_RUNTIME_DIR/wrenway-proto/`: the HAL is `hal/hal.sock`, each HAL plugin is one more socket in `hal/`, and the agent relay's control socket is `relay.sock`. The core keeps its revisions in `$XDG_RUNTIME_DIR/wrenway-proto/PROTOTYPE-wipe-me-store.json`; `--fresh` wipes it.

The core prompt understands `help`. You can type commands, or pipe them in as below. `wait N` lets time pass in a piped script. Lines starting `core → HAL` are hook calls; lines starting `⇢` are what the web server would push to the browser.

## 1. Primitive hooks, declarative per area

```sh
printf 'allow tablets visitors\nstatus\n' | $B/wrenway-core --hal mock --fresh
```

- At start the core pushes every area to the mock: `Networks1`, `Firewall1`, `InternetOff1`, `Counters1`, `Dns1`, `Dhcp1`. Lines starting `[mock HAL]` show the whole state each area converged to.
- `allow tablets visitors` changes one rule, and only `Firewall1.Apply` is called again, with the **whole** firewall: every group, not just the change. That is what lets a HAL converge without a reload, and what lets a rollback simply hand each area its old state.
- DNS and DHCP are stubs with tiny states, there to show the pattern holds.

In the code: the traits are in `hooks/src/lib.rs`. `core/src/lib.rs`, `fn areas`, turns a revision into one state per area, and `fn converge` pushes only the areas that differ from what was last pushed.

## 2. Feature hook: schedules

**The core's base implementation**, with the mock (which doesn't take schedules over):

```sh
printf 'schedule-now tablets 2\nstatus\nwait 125\nstatus\n' | $B/wrenway-core --hal mock --fresh
```

- `schedule-now tablets 2` adds a schedule whose block runs from now for two minutes. The core works out in a real time zone (`America/New_York`; set `WRENWAY_TZ` to change it) that a block is running. It then calls the primitive hook `InternetOff1.Apply` with "internet off for `tablets` until 03:56", say.
- After the block ends, the next tick sends `InternetOff1.Apply` with no entries.
- The test `base_schedules_end_at_the_right_instant_across_a_dst_change` checks a night block over the night that daylight saving time ends.

**A HAL that takes the feature over**, with the made-up hardware model. Use two terminals:

```sh
# terminal 1: the HAL
$B/hal-example-x86-2nic
# terminal 2: the core
printf 'schedule-now tablets 2\nstatus\n' | $B/wrenway-core --fresh
```

- `status` now says "schedules: enforced by the HAL (feature hook Schedules1)". The core calls `Schedules1.Apply` with the whole set of schedules, and `InternetOff1` gets no schedule entries.
- Terminal 1 shows the nft rules with `meta day` and `meta hour` that the model would write, so the kernel starts and ends blocks even while the core is down.
- `$B/hal-example-x86-2nic --no-schedules` makes the same HAL leave schedules to the core.

In the code: the HAL says `fn schedules(&self) -> Option<&dyn Schedules>`. The default answer, `None`, means "I don't take it over". Over Varlink, the HAL either lists `org.wrenway.hal.Schedules1` at the handshake or it doesn't.

## 3. Versioning: a core refuses a HAL that's too old

Each interface has its major version in its name (`Firewall1`). At connect the core asks the HAL which interfaces it serves (Varlink's `GetInfo`) and checks them against its own needs. To see a refusal, pretend the core is a later release that needs `Firewall2`:

```sh
WRENWAY_PRETEND_NEWER_CORE=org.wrenway.hal.Firewall2 $B/wrenway-core --hal mock </dev/null; echo "exit code $?"
```

It prints `REFUSED: HAL hal-mock lacks required hook interface org.wrenway.hal.Firewall2 (it offers: …)` and exits with code 2. Nothing is pushed to a refused HAL. The test `a_hal_too_old_for_a_required_interface_is_refused_by_name` does the same with a mock that lacks `InternetOff1`, and gets the typed error `Refused::MissingInterface { needed: "org.wrenway.hal.InternetOff1", … }`.

## 4. Swappable HALs

The same `wrenway-core` program runs with each HAL below. Only the program on the socket changes.

**The mock, in `cargo test`.** `core/tests/hooks.rs` loads the mock straight into the core. The last test serves the same mock on a real socket, so the core's `VarlinkHal` handset is tested too.

**The CLI HAL: you are the hardware.**

```sh
# terminal 1
$B/hal-cli                # add --schedules to claim the schedules feature
# terminal 2
$B/wrenway-core --fresh
```

- Terminal 1 prints each hook call with its JSON. Press Enter to accept the suggested reply, type your own JSON reply, or type `fail nft said no`. At connect there are six calls, one per area.
- Type a wrong-shaped reply, such as `{"nonsense": true}`. The core reports "HAL answered nonsense: … missing field `summary`", because it checks every reply against the hook's type.
- With no call waiting, type an observation: `link-down wan0`, `new-mac 02:00:00:00:00:07 lan0`. Terminal 2 prints it as an event for the web UI.

**The agent relay: an agent is the hardware.**

```sh
# terminal 1
$B/hal-agent-relay
# terminal 2
$B/wrenway-core --fresh
# terminal 3, the "agent"
C=unix:$XDG_RUNTIME_DIR/wrenway-proto/relay.sock
varlinkctl call $C org.wrenway.dev.Relay1.Next '{}'                  # the oldest waiting hook call, with its id
varlinkctl call $C org.wrenway.dev.Relay1.Answer '{"id":1,"reply":{"summary":"ok"}}'
$B/hal-agent-relay next                                              # the same, with the tiny CLI
$B/hal-agent-relay answer 2                                          # a default reply of {"summary": …}
$B/hal-agent-relay fail 3 nft said no
$B/hal-agent-relay watch                                             # every call as it arrives (Next with --more)
$B/hal-agent-relay emit '{"kind":"new_mac","mac":"02:00:00:00:00:42","port":"lan0"}'
varlinkctl introspect $C org.wrenway.dev.Relay1                      # what an agent can call
```

Answer the six calls from connect, then type `speedtest` in terminal 2. The relay parks a streamed call; answer it in parts:

```sh
$B/hal-agent-relay next      # say it is id 7
$B/hal-agent-relay answer 7 '{"percent":50,"down_mbps":100.0,"done":false}' --continues
$B/hal-agent-relay answer 7 '{"percent":100,"down_mbps":100.0,"up_mbps":20.0,"done":true}'
```

**The hardware-model HAL.** `$B/hal-example-x86-2nic`, as in point 2. The production equivalent is one such program per model, packaged in that model's installer, run as its own systemd unit with `CAP_NET_ADMIN`. The core program is the same for every model.

**Any HAL from the shell.** Varlink describes itself, so `varlinkctl` works on any of them with no extra code:

```sh
H=unix:$XDG_RUNTIME_DIR/wrenway-proto/hal/hal.sock
varlinkctl info $H
varlinkctl introspect $H org.wrenway.hal.Firewall1
varlinkctl call --more $H org.wrenway.hal.Wan1.SpeedTest '{}'
```

## 5. Streaming: a long hook, and the observation stream

```sh
# terminal 1
$B/hal-example-x86-2nic
# terminal 2
printf 'speedtest\nwait 15\n' | $B/wrenway-core --fresh
```

- `speedtest` is a long hook. Progress streams back as five `⇢ job speed-test` lines over three seconds, which is what the web server would forward as a job's progress.
- Meanwhile the observation stream, a long-lived call on a connection of its own, reports a fake `LinkDown wan0`, `LinkUp wan0` and then a new MAC address ("a new device in Untrusted"). The core relays each one as an event.

## 6. A Tailscale-style bundle

```sh
# terminal 1
$B/hal-example-x86-2nic
# terminal 2: the bundle's HAL half, in the HAL socket directory
$B/tailscale-hal-plugin
# terminal 3
printf 'status\ntailscale on\ntailscale status\n' | $B/wrenway-core --fresh
```

- The core-side plugin (`bundles/tailscale/src/lib.rs`) says it needs `org.wrenway.plugin.tailscale.Tailscale1`. At connect the core asks every socket in the HAL directory which interfaces it serves, so `status` lists `HAL plugins: org.wrenway.plugin.tailscale.Tailscale1`.
- `tailscale on` becomes part of the revision like any other setting, and the core pushes it to the plugin's `Tailscale1.Apply`. Terminal 2 prints the `tailscale up …` command it would run.
- Stop terminal 2 and run `tailscale on` again. The core refuses: "plugin tailscale needs org.wrenway.plugin.tailscale.Tailscale1, and no HAL plugin in the HAL socket directory serves it".
- Two sockets serving one interface are refused too, since there is one HAL per appliance.

## 7. Revisions: pending, confirmed, reverted, and surviving crashes

**Confirm or revert** (a short window so you needn't wait 90 s):

```sh
printf 'management tablets on\nallow tablets visitors\nstatus\nwait 12\nhistory\n' | $B/wrenway-core --hal mock --fresh --confirm-secs 10
```

- Giving `tablets` management access is risky. It is applied to the running state at once, and it becomes revision #2, **PENDING**.
- While it is pending, other changes are refused ("revision #2 is waiting for confirm").
- Nobody confirms, so after 10 s the core reverts it, pushes the old firewall, and records the revert as a revision of its own (#3). `history` shows `#2 reverted`, `#3 confirmed`.
- Replace `wait 12` with `confirm` to keep it instead.

**A restarted core boots from the last confirmed revision:**

```sh
printf 'management tablets on\n' | $B/wrenway-core --hal mock --fresh     # the core stops while #2 is pending
printf 'history\n' | $B/wrenway-core --hal mock                           # no --fresh: the same store
```

The second run says "boot: revision #2 was still pending when the core stopped, so it is reverted; booting from #3", and pushes #3 to the HAL.

The prototype picks **boot option A: the core pushes the last confirmed revision right after it starts.** The HAL keeps no state of its own; until the core is up, the box holds whatever the OS booted with (factory: closed). Option B, below, is the other one the research named.

**A HAL crash during the confirm window:**

```sh
# terminal 1
$B/hal-mock
# terminal 2
$B/wrenway-core --fresh --confirm-secs 60
#   type: management tablets on
# terminal 1: press Ctrl-C to "crash" the HAL, then start $B/hal-mock again
# terminal 2: type status, then confirm
```

- Terminal 2 says "lost the HAL (observation stream ended); reconnecting. The confirm window keeps running." It then says "reconnected to hal-mock; every area re-applied from the running revision".
- The new mock receives all six areas, with `tablets` still having management access (the pending revision), and `status` shows the same countdown.
- `confirm` still works. The timer is the core's, so a HAL crash never moves it.
- The test `over_varlink_a_crashed_hal_gets_every_area_back_and_the_window_survives` does this over a real socket.

## What is stubbed

- Every OS call: nft, networkd and `tailscale` are printed, never run. DNS and DHCP are minimal areas.
- No REST API or WebSocket: the core has a prompt, and events are printed as `⇢ …`.
- Overrides, pauses and filtering are not modelled. A pause is not "internet off", so it would need an area of its own.
- No systemd units, no peer-credential check on the socket, no timeouts on hook calls.
- Only major version 1 of each interface exists; "speaking v1 and v2 side by side" isn't built.
- The store is a JSON scratch file, and the "web UI" confirm is the `confirm` command.

## What was awkward

1. **zlink's `#[service]` macro fixes a HAL's interface list at compile time.** A HAL that decides at start whether it takes schedules over, and the generic CLI and agent HALs, can't use it. So `varlink/src/serve.rs` has a hand-written dispatcher, about 150 lines, that answers `GetInfo` itself.
   - A side effect is good: unknown methods and bad parameters get proper Varlink errors (`MethodNotFound`, `InvalidParameter`). The research had seen connection resets instead.
   - A side effect is bad: the IDL in `hooks/idl/` is written by hand, so nothing checks it against the Rust types yet. The research wanted it generated from Rust and checked in CI.
2. **A zlink server handles one call at a time.** While one call is waiting (a person typing at the CLI HAL, an agent thinking), no other call is answered and no stream moves, the observation stream included. Streams don't block each other, so long work belongs in a streamed hook, as the speed test does. The agent relay runs its control socket as a second server to get around it.
3. **Areas are not fully independent.** The firewall area names groups, but nft needs interface names (`lan0.20`), which come from the networks area. So the hardware HAL remembers the last networks state (`hals/example-x86-2nic`, `ifname`). Either areas carry what they need, or the HAL has to keep some state between areas.
4. **Boilerplate per HAL.** Each HAL writes eight one-line accessors (`fn firewall(&self) -> &dyn Firewall { self }`). Async hooks need the `async_trait` crate to work behind `dyn`. One name clashed: the trait is `InternetOffHook`, because `InternetOff` is the entry type.
5. **Crash detection rides on the observation stream ending.** It works and costs nothing, but a HAL that hangs without dying is never noticed: there are no timeouts.
6. **Small snags.** zlink writes floats as `4.800000000000000000000e+02`, which is valid but ugly in `varlinkctl`. zlink's server isn't `Send`, so the HALs run single-threaded. Socket paths must fit in 108 bytes, which is why the sockets live in `$XDG_RUNTIME_DIR`.

## Open questions for the owner

1. **Trait style.**
   - The prototype has one trait per area, each handed out by `Hal` (`hal.firewall().apply(state)`). Is that readable, or would one big `Hal` trait with `apply_firewall`, `apply_networks` and so on read better?
   - On zlink's style: given awkward points 1 and 2, should a HAL be one server with one dispatcher (as here), or one socket per area so areas can converge at the same time? My recommendation is **one server**, and **every slow hook a streamed one**. The core pushes areas one after another anyway.
2. **Granularity.** Nine interfaces: six areas, `Wan1` (only the speed test so far), `Observe1`, and the `Schedules1` feature. Is one interface per area right, too fine, or too coarse? Should networks and firewall be one area, given awkward point 3?
3. **Who declares a plugin's hooks?**
   - Here the bundle declares them in its own crate (types, interface name, IDL), and both halves build against it.
   - The alternatives: the HAL plugin declares them in its IDL and the core plugin follows; or this project keeps a registry of plugin interfaces.
   - How a plugin's firewall rules coexist with the HAL's is still open, and isn't touched here.
4. **Boot.** Which option?
   - **A (built):** the core pushes the last confirmed revision after it starts.
   - **B:** the HAL reads a file the core writes on every confirm, so it converges at boot before the core is up.
   - **C:** a hook such as `Commit`, which the core calls on confirm, so the HAL writes its own boot config. This is how an adoption plugin writes a switch's startup config only on confirm.
5. **The base implementation needs the core running for a block to *start*.** The HAL lifts "internet off" at its end time by itself, but under the base implementation a block doesn't begin while the core is down. Is that acceptable, given that a HAL with `Schedules1` closes the gap?
6. **A plugin's settings in a revision.** Here `tailscale` is a typed field in the core's state, so the core is built with the plugin. Should a revision instead hold each plugin's settings as opaque data under its name, to match the REST API's `plugins/<plugin>/…`?
7. **While a risky change is pending, every other change is refused.** It's the simplest rule. Is it the right one?
8. **The CLI HAL asks about every call, six of them at each connect.** Is that what you want for manual testing, or should it accept `Apply` calls by itself and stop only on the ones you mark?
