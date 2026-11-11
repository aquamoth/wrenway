# Swappable HAL implementations in Rust

Research date: 2026-11-11. Ticket: #28. Builds on [Research: prior art for a hardware abstraction layer](https://github.com/aquamoth/wrenway/issues/13), whose findings sit on the branch `research/hal-prior-art` (file `docs/research/hal-prior-art.md`). Its "Cross-cutting choices", point 5, sketched in-process versus out-of-process; this note settles it.

**Question.** How can the core load one of several HAL implementations, swapped as easily as DLLs: a mock HAL for unit tests, an agent-driven HAL, a CLI HAL for manual testing, and one HAL per hardware model in production? Which mechanism should we pick?

**How to read this.** Every claim links to a primary source: official docs, a spec, or source code at a named tag or commit. **[tested]** means I compiled and ran it myself on 2026-11-11, with Rust 1.98.1 on Linux; the experiments are described under [Experiments](#experiments). **[from source]** means I read it in upstream code or docs but did not run it. **[unverified]** means I found no primary source. Analysis and opinion are labelled as such. Terms follow `CONTEXT.md` and the progress comment on [Grilling: the HAL contract](https://github.com/aquamoth/wrenway/issues/16): Core, HAL, Store, Web server, Plugin, primitive hook, feature hook, base implementation.

Interface names such as `org.wrenway.hal.Firewall1` are placeholders. Choosing the real prefix is left open.

## TL;DR

- **Yes, Rust traits are compiled in.** Generics are copied out per type at compile time. `dyn Trait` picks the implementation at run time through a table of function pointers, but every implementation still has to be compiled into the same program. Rust has no stable ABI, so a `.so` built separately cannot safely hand the core a plain `dyn Trait` ([Rust reference][ref-layout]).
- **Rust DLLs work, with caveats, and we shouldn't use them.**
  - `abi_stable` loaded a HAL `cdylib` through a trait with a default method, and refused HALs built against an incompatible interface version **[tested]**.
  - But it accepts only a library that is the same as the core or newer. A core whose hook trait gained even a defaulted method refuses every HAL built before that change **[tested]**, [from source][abi-check].
  - It has had no release since October 2023 ([crates.io][abi-crates]). It never unloads a library ([README][abi-readme-unload]). And the HAL would run inside the core's process, with the core's privileges.
  - `stabby` is maintained, but its README warns about trait-object performance on stable Rust since 1.78, and it has no async traits ([README][stabby-warn], [README][stabby-async]). Bevy deprecated and then removed its own dynamic plugins as unsound ([#11969][bevy-11969], [#14534][bevy-14534]).
- **WebAssembly fits sandboxed logic, not a HAL.**
  - WIT has semver-gated items and streams, and wasmtime matches versions by semver ([WIT.md][wit-gates], [linker.rs][wt-semver]).
  - But WIT has no optional exports yet ([WIT.md][wit-optional]), so a feature hook becomes a second world **[tested]**. Wasmtime calls its own async support "very incomplete" ([config.rs][wt-async]).
  - Above all, WASI has no netlink and no way to run `nft`, `ip` or `tailscale` ([WASI 0.3.2][wasi-proposals]). A Wasm HAL would only call back into a host that does the real work.
- **A separate process speaking Varlink covers every requirement.** I tested a mock HAL process built with `zlink`. It answers a `GetInfo` handshake listing its hook interfaces. A newer core refuses it by name. Progress and the observation stream arrive as `more` replies. A feature hook is just an interface that the HAL lists or doesn't. `varlinkctl`, part of systemd since v255 and on Debian 13 (systemd 257), introspects it and calls it from the shell **[tested]**.
- **The process boundary also gives the privilege split for free.** The HAL runs as its own systemd service with `CAP_NET_ADMIN` ([systemd.exec][sd-ambient]). The core and the web server never hold it. A Tailscale bundle's HAL half is one more small Varlink service with its own socket, unit and capabilities, discovered the way systemd's userdb discovers providers ([USER_GROUP_API.md][sd-userdb]).
- **Prior art agrees.** Zed keeps one WIT snapshot per extension API version and dispatches on the version each extension declares ([wit.rs][zed-dispatch]). nushell plugins are processes that exchange a semver `Hello` ([protocol_info.rs][nu-compat]). proxy-wasm exports a version marker function ([spec][pw-marker]). Bevy and Tauri compile plugins in ([#14534][bevy-14534], [Tauri][tauri-plugins]).
- **Recommendation:** one Rust crate holds the hook traits. Unit tests use an in-process mock HAL that implements them. Every other HAL runs as a separate process that serves the same traits over Varlink (`zlink`): the production HAL for each hardware model, the CLI HAL, the agent-driven HAL, and the HAL halves of plugin bundles. Each area and each feature hook gets its own interface, with the major version in its name. [Details below](#recommendation).

## Are Rust traits "statically linked"?

A plain answer for the owner, who asked.

- **A trait** is a list of methods that a type promises to have. A HAL would be any type that implements, say, `trait Hal { fn apply_firewall(…); … }`.
- **Generics** (`fn run<H: Hal>(hal: H)`): the compiler writes a separate copy of `run` for each HAL type it is used with. This is fast, and the choice is fixed when the program is built.
- **Trait objects** (`Box<dyn Hal>`): one copy of `run` calls the HAL through a table of function pointers (a *vtable*), so the HAL can be chosen at start-up from a setting ([trait objects][ref-vtable]). But every implementation it can choose from is still compiled into the same binary.
- **Why not just load a `.so`?** Rust does not promise how it lays out types or vtables: "Type layout can be changed with each compilation" ([type layout][ref-layout]). A `dyn Hal` built by one compiler run can't safely be used by code built in another, even with the same compiler version ([Bevy #11969][bevy-11969]). The `cdylib` crate type exists for libraries "loaded from another language" ([linkage][ref-cdylib]), which means through a C ABI. `abi_stable` and `stabby` generate that C ABI layer for you.
- **Async hooks** (long hooks that stream progress) make it harder: a trait with an `async fn` cannot be a `dyn` trait at all ([dyn compatibility][ref-dyn-async]); the compiler says "method `apply_firewall` is `async`" **[tested]**. The usual fix is a method that returns a boxed future, which works **[tested]**.

So "swap like a DLL" in Rust means one of three things: compile the choice in, build a C ABI layer around the trait, or put the HAL in another process.

## The options at a glance

| | Compiled in (generics or `dyn`) | Rust DLL (`abi_stable`, `stabby`) | Wasm component (wasmtime, WIT) | Separate process (Varlink, gRPC, …) |
| --- | --- | --- | --- | --- |
| Swap without rebuilding the core | no | yes, at start | yes, at start | yes, at any time |
| Refuse a HAL that's too old | at compile time | at load, by layout and version **[tested]** | at link, by semver ([linker.rs][wt-semver]) | at handshake, by interface name **[tested]** |
| Feature hook with a base implementation in the core | `Option<&dyn Feature>` **[tested]** | defaulted trait method **[tested]**; older HALs refused | a second world **[tested]** | the HAL lists the interface or doesn't **[tested]** |
| Streaming | async, boxed futures | needs FFI-safe futures | `stream<T>`, "very incomplete" | `more` replies (Varlink) **[tested]**, server streams (gRPC) |
| `CAP_NET_ADMIN` kept off the web server | no: one process | no: one process | the host holds it | yes: its own systemd unit |
| Plugins add hooks | rebuild the core | load more libraries | more components | more sockets |
| Cost for an agent to write a HAL | lowest | high (unsafe FFI types) | high (toolchain, sandbox) | low, given an SDK crate |
| Any language | no | C ABI only | many | any |

## Option 1: compiled into the core

**How it works.** The hook traits live in a crate. The core takes `Box<dyn Hal>`, or is generic over `H: Hal`. A cargo feature or a start-up setting picks the implementation.

- **Versioning.** Nothing to detect: the compiler checks every HAL against the trait. A new required method breaks every HAL's build until it is implemented.
- **Default implementations.** A trait method can have a body. For a feature hook a better shape is `fn schedules(&self) -> Option<&dyn Schedules> { None }`: `None` means the core runs its base implementation, and a HAL that takes over returns itself **[tested]**. A default body inside the trait could only call the HAL's own methods, and the base implementation needs the core's own state (timers, the store), so it belongs in the core, not in the trait (analysis).
- **Streaming.** `dyn` rules out `async fn` **[tested]**, so long hooks return `Pin<Box<dyn Future>>` or a boxed stream.
- **Privileges.** The HAL runs in whatever process the core runs in. If that process also parses HTTP, the web server holds `CAP_NET_ADMIN`. Splitting the web server off the core then needs an IPC boundary of its own somewhere else (analysis).
- **Plugins extending the hooks.** A plugin's HAL half has to be compiled into the core. That rules out shipping a plugin on its own, which [Research: plugin OS components on a read-only appliance image](https://github.com/aquamoth/wrenway/issues/29) expects (analysis).
- **Effort.** Lowest: implement a trait and run the tests.
- **Prior art.** netavark's firewall drivers are a closed enum (`hal-prior-art.md`, "Rust projects"); Bevy plugins are added with `add_plugins` ([#13080][bevy-13080]); a Tauri plugin "is composed of a Cargo crate" ([Tauri][tauri-plugins]).

**Verdict (analysis):** right for the mock HAL in unit tests, wrong for production HALs and plugins.

## Option 2: Rust dynamic libraries

### `abi_stable` 0.11.3

**How it works.** An interface crate declares the trait with `#[sabi_trait]` and a *root module* (a struct of function pointers). The HAL is a `cdylib` that exports the root module. The core loads it with `RootModule::load_from_file` ([README][abi-readme]).

- **Versioning.**
  - At load time it checks the `abi_stable` ABI and then "Types are recursively checked … before any function can be called" ([README][abi-readme-safety]).
  - It reads the interface crate's semver from `package_version_strings!()`, where `0.y` and `x.0` bumps are breaking ([library_evolution.rs][abi-evolution]).
  - Methods may be added "at the end, preferably as default methods" ([sabi_trait docs][abi-extend]).
  - My test (see [E1](#e1-abi_stable-across-a-cdylib-boundary)) showed what that buys:
    - same version: loads, and the HAL's override of a feature hook runs **[tested]**;
    - an older core with a newer HAL (1.0 core, 1.1 HAL): loads **[tested]**;
    - a newer core with an older HAL (1.1 core, 1.0 HAL): **refused**, "too many fields: expected 4, found 3" **[tested]**. The check rejects any prefix type where the core expects more fields than the library has ([abi_checking.rs][abi-check]);
    - a major bump (2.0 core, 1.1 HAL): refused, "incompatible package versions" **[tested]**.
  - So an old HAL is reliably refused. But every core release that adds a hook method forces every HAL to be rebuilt before it loads (analysis).
- **Default implementations.** Defaulted methods work across the boundary **[tested]**. The fallback to the default only covers trait objects that come "from a previous version of the library" when several versions pass objects among themselves ([sabi_trait docs][abi-default]), which is not our case.
- **Streaming.** No async support in `abi_stable` [unverified: I found none in its docs]. The FFI-safe futures crate `async-ffi` is the usual companion [unverified].
- **Privileges.** The library runs inside the core process.
- **Plugins.** More libraries can be loaded. There is no unloading: it is a stated "non-feature" ([README][abi-readme-unload]), and `load_from` leaks the library on purpose ([root_mod_trait.rs][abi-leak]).
- **Upkeep.** The last release was 0.11.3 on 2023-10-12, and the repository has had no push since then ([crates.io][abi-crates]). The safety checks exist "purely to detect programming errors" and assume "dynamic libraries come from a benign source" ([README][abi-readme-safety]).

### `stabby` 72.1.16

- `#[stabby::stabby]` on a trait generates an ABI-stable vtable. Exports carry "canaries" with the compiler version and optimisation level, and imports check type reports at load time ([README][stabby-canary]).
- A warning at the top says that since Rust 1.78 its trait-object vtables go into a global set that grows with each type-and-trait pair, and suggests nightly or an older compiler ([README][stabby-warn]).
- `stabby` "doesn't support async traits yet": async methods must return its `DynFuture` ([README][stabby-async]).
- It is actively released (72.1.16 on 2026-07-20, [crates.io][stabby-crates]).

### Prior art: Bevy

- Bevy shipped `bevy_dynamic_plugin` and deprecated it in 0.14 because "The current implementation for dynamic plugins is unsound" ([#13080][bevy-13080]).
- The issue behind it notes that `dyn` vtable layouts "are not guaranteed" and that plugins "must be built with the exact same Bevy and Rust versions" ([#11969][bevy-11969]).
- It was removed in July 2024 ([#14534][bevy-14534]).

**Verdict (analysis):** a DLL HAL gets the start-up swap the owner pictured, but no privilege split and no crash isolation. It forces lockstep rebuilds, and its main crate is unmaintained.

## Option 3: WebAssembly components

**How it works.** The hooks are written in WIT. A HAL is a component compiled to `wasm32-wasip2`. The core embeds wasmtime and instantiates the HAL against a world.

- **Versioning.**
  - A WIT package carries a semver version, and items are gated with `@since(version = …)`, `@unstable` and `@deprecated` ([WIT.md][wit-gates]).
  - Wasmtime resolves imports by semver: a component that imports `a:b/c@0.2.0` gets the host's `0.2.1` ([linker.rs][wt-semver]).
  - Zed builds on this. It keeps a WIT snapshot per API version (`since_v0.0.1` … `since_v0.8.0`), reads a `zed:api-version` custom section from each extension, and instantiates the matching binding ([wasm_host.rs][zed-section], [wit.rs][zed-dispatch]). It refuses versions outside a supported range ([wit.rs][zed-range]).
- **Default implementations.**
  - Optional exports don't exist yet: "In the future, when `optional` export is supported…" ([WIT.md][wit-optional]).
  - My WIT sketch uses two worlds, `hal` and `hal-with-schedules`, plus an import `base-schedules` that offers the core's base implementation to a HAL that wants to delegate. `wit-parser` 0.263 accepts it **[tested]** ([E3](#e3-a-hal-in-wit)).
- **Streaming.**
  - `async`, `stream<T>` and `future<T>` shipped in a WASI release and "are not open to breaking changes before the final 1.0" ([Explainer][cm-async]). WASI 0.3.0 was released on 2026-06-11 ([WASI releases][wasi-releases]).
  - Wasmtime v50.0.1 turns the async ABI on by default when its crate feature is on, but its doc comment says: "Wasmtime's support for this feature is _very_ incomplete" ([config.rs][wt-async]).
- **Privileges.**
  - The sandbox is the point, and here it is also the problem. WASI 0.3.2's proposals are `cli`, `clocks`, `filesystem`, `http`, `random` and `sockets` (TCP, UDP and name lookup) ([WASI][wasi-proposals]). There is no netlink and no way to start a process.
  - A HAL must drive nftables, Kea or dnsmasq, Unbound and `tailscale`. Each of those would need a host function, so the real HAL would live in the host anyway. Zed shows the pattern: extensions ask the host to run processes under a `process:exec` capability ([capabilities][zed-caps]) (analysis).
- **Plugins.** More components, each with its own world. This could suit *core-side* plugin logic in [Grilling: the plugin architecture](https://github.com/aquamoth/wrenway/issues/31), not the HAL (analysis).
- **Effort.** A HAL needs the Wasm target, `wit-bindgen` and a sandbox it must keep escaping. This is the highest effort for an agent (analysis).
- **Prior art.** proxy-wasm marks its ABI version with an exported function, `proxy_abi_version_0_2_1` ([spec][pw-marker]). Its next version adds a registry of host feature flags ([HOST_FEATURES.md][pw-features]), which is the same idea as our capability facts.

**Verdict (analysis):** don't use it for the HAL. Keep it in mind for sandboxed core-side plugins.

## Option 4: separate processes with a versioned protocol

The HAL is its own program. The core connects to it over a Unix socket and calls the hooks as remote methods.

### Varlink with `zlink`

[Varlink](https://varlink.org/) is JSON over a Unix socket, with an interface definition language and built-in introspection. systemd uses it throughout, and `varlinkctl` ships with systemd since v255 ([NEWS][sd-news-varlinkctl]). Debian 13 has systemd 257.13 ([packages.debian.org][deb-systemd]). [`zlink`](https://github.com/z-galaxy/zlink) 0.8.0 is a Rust implementation with `#[service]` and `#[proxy]` macros for the two sides, and it can generate code from IDL files ([README][zl-readme]).

- **Versioning.**
  - Varlink interfaces carry no version number. You only extend an interface, and "If you break the API or remove stuff, just release it with a new name, commonly done by adding a number to the interface name" ([FAQ][vl-version]). Extensions go into optional fields, whose omission must keep the old behaviour ([FAQ][vl-extend]).
  - `org.varlink.service.GetInfo` returns the vendor, product, version and the list of interfaces a service implements ([Service.md][vl-getinfo]). `GetInterfaceDescription` returns each interface's IDL, which zlink generates from the Rust signatures ([service.md][zl-getinfo]).
  - In my test the core reads `GetInfo` at start. Asked to require `org.wrenway.hal.Firewall2` from a HAL that offers `Firewall1`, it refuses with "HAL lacks required hook interface org.wrenway.hal.Firewall2" **[tested]** ([E2](#e2-a-varlink-hal-with-zlink)).
  - A core can accept `Firewall1` *and* `Firewall2` during a transition, the way Zed serves several API versions and the REST API serves `/api/v1` beside `/api/v2` (analysis).
- **Default implementations.** A feature hook is its own interface (`org.wrenway.hal.Schedules1`). The HAL takes the feature over by listing it in `GetInfo`; otherwise the core runs its base implementation **[tested]**. One zlink service can implement several interfaces through a per-method `interface` attribute ([service.md][zl-multi]).
- **Streaming.**
  - A call with `more: true` gets several replies, each marked `continues`, until the last. A client that loses interest closes the connection ([Method-Call][vl-more]). zlink exposes this as `#[zlink(more)]` methods that return a stream ([service.md][zl-more]).
  - In my test, `Apply` streamed four progress steps and `Observe` streamed events on its own connection, while the core went on using the first connection **[tested]**.
  - zlink's book recommends a dedicated connection per subscription ([client.md][zl-conn]). That suits one observation stream.
- **Privileges.**
  - The HAL runs as its own systemd service: its own `User=`, `CapabilityBoundingSet=CAP_NET_ADMIN` and `AmbientCapabilities=CAP_NET_ADMIN`. The latter lets a non-root process keep the capability ([systemd.exec][sd-ambient], [systemd.exec][sd-bounding]).
  - The socket's file permissions decide who may connect ([FAQ][vl-access]), and zlink exposes the peer's uid, gid and pid ([peer_credentials.rs][zl-creds]). So the HAL can check that the caller is the core.
  - The core and the web server stay unprivileged whether or not they are one process (analysis).
  - The HAL will probably need more than `CAP_NET_ADMIN`, for example to write daemon configs under `/run` and restart daemons through systemd. Its own unit is where that grant can be kept narrow (analysis).
- **Plugins extending the hooks.**
  - A Tailscale bundle's HAL half is a small service serving, say, `org.wrenway.plugin.tailscale.Hal1`, under its own unit and capabilities. It drives the real `tailscaled`. The core plugin declares that it needs that interface (analysis).
  - Discovery has a model in systemd's user database: every provider binds a Varlink socket in one directory, and clients query all of them ([USER_GROUP_API.md][sd-userdb]). For us that would be one directory of sockets: the HAL plus one socket per HAL plugin. The core reads `GetInfo` from each and refuses two providers of one interface, since there is exactly one HAL per appliance (analysis).
- **Swapping.** Point the core at another socket, or start another unit. Nothing is rebuilt (analysis).
- **Effort.**
  - Each side is a Rust trait or `impl` block with a macro on it ([README][zl-readme]). Given a small SDK crate that holds the hook types and a `serve(hal)` function, a new HAL is the same work as an in-process one, plus a `main` (analysis).
  - The conformance suite can talk to any HAL over its socket, in the VM lab, whatever language the HAL is in (analysis).
  - `varlinkctl info`, `introspect` and `call --more` worked against the mock HAL with no extra code **[tested]**. That is the CLI for manual testing in its simplest form.
- **Costs.**
  - A protocol to keep compatible, and a second process to supervise.
  - JSON parsing, which zlink's authors judge fine "for IPC-sized messages" ([design.md][zl-json]).
  - zlink's `Server::run` future is not `Send` because of a compiler bug, so the server runs on a single-threaded runtime or a `LocalSet` ([service.md][zl-send]).
  - zlink is pre-1.0 and changes quickly: 0.8.0 shipped on 2026-10-29 ([crates.io][zl-crates]).
  - One rough edge: the book says unknown methods get the standard `MethodNotFound` reply ([service.md][zl-notfound]). Against 0.8.0, `varlinkctl` saw "Connection reset by peer" for an unknown method, an unknown interface and a missing parameter; the server kept running **[tested]**. Detecting hooks through `GetInfo`, as above, doesn't depend on that reply.

### The alternatives to Varlink

- **gRPC with `tonic`** (0.14): unary and bi-directional streaming ([README][tonic-readme]). Packages are versioned by convention (`wrenway.hal.v1`) [unverified for us]. `tonic-build` needs the `protoc` compiler ([README][tonic-protoc]). The messages are binary over HTTP/2, so poking a HAL by hand needs extra tools that systemd doesn't ship (analysis).
- **Cap'n Proto with `capnp-rpc`**: object capabilities and promise pipelining, but the Rust crate is "level one" of the protocol ([README][capnp-level]). It needs the `capnp` schema compiler, and the wire format is binary (analysis).
- **JSON-RPC (`jsonrpsee`)**: subscriptions, but no standard interface description or introspection, so versioning and capability discovery would be our own convention (analysis).
- **Existing process-based plugin hosts in Rust.**
  - nushell runs each plugin as a process. Both sides send a `Hello` with a semver protocol version and optional features, and the lower version must match `^` of the higher ([protocol_info.rs][nu-compat], [protocol_info.rs][nu-features]).
  - netavark runs network plugins as binaries that speak JSON with an `api_version` (see `hal-prior-art.md`).
  - Tauri bundles helper programs as *sidecars* ([sidecar.mdx][tauri-sidecar]).

**Verdict (analysis):** Varlink fits best. It is native to the first platform's systemd, introspectable, plain JSON that an agent can read and write, and its `more` replies match our streams.

## The four HALs the owner asked for

These are analysis built on the tested pieces above.

- **Mock HAL for unit tests.** An in-process struct implementing the hook traits. No socket and no process, so core unit tests stay fast. The same mock can also run behind `serve()` to test the core's Varlink client.
- **CLI HAL for manual testing.** A HAL process that prints each incoming hook call and lets a person type the reply. Because Varlink is self-describing JSON, one generic program can do this for every interface, using the IDL from the SDK. To drive a real HAL by hand, `varlinkctl call` already works **[tested]**.
- **Agent-driven HAL.** The same relay with a control interface instead of a terminal: `Next` (a `more` call streaming pending hook calls) and `Answer(id, reply)`. An agent drives it with `varlinkctl` from its shell, or through a thin MCP tool. The relay can also record a session as a replayable fixture.
- **One HAL per hardware model.** One binary and one systemd unit per model, packaged into that model's installer. The core binary is the same for every model.

## Recommendation

**Use a combination: Rust traits as the seam inside the core, and Varlink between processes.**

1. **One crate (`wrenway-hal`) holds the hook traits and types.**
   - One trait per area for primitive hooks: firewall, networks, DNS, DHCP, RADIUS, counters. Each takes its area's whole desired state, as [Grilling: the HAL contract](https://github.com/aquamoth/wrenway/issues/16) settled.
   - One trait per feature hook. The HAL exposes each through `Option<&dyn Feature>`, so `None` means the core's base implementation runs **[tested]**.
   - Long hooks return a progress stream. There is one observation stream.
2. **Unit tests use an in-process mock** that implements those traits.
3. **Every other HAL is a process serving those traits over Varlink with `zlink`.** That covers the production HAL for each model, the CLI HAL, the agent-driven HAL, and each plugin's HAL half. The core holds a `VarlinkHal` client that implements the same traits, so the core cannot tell a mock from a remote HAL.
4. **Versioning:**
   - each area and each feature hook is its own Varlink interface with its major version in the name (`…Firewall1`);
   - within a major version, changes are only additive, through optional fields;
   - the core reads `GetInfo` at start, picks the highest common major for each required interface, and refuses with a typed error naming what is missing;
   - feature-hook interfaces are optional, and absent means the base implementation runs;
   - the IDL is generated from the Rust code and checked into the repo, so CI flags a breaking change. This mirrors how the OpenAPI document is generated from Rust in `docs/design/rest-api.md`.
5. **Privileges:**
   - the HAL is its own unit with `User=`, `CapabilityBoundingSet=` and `AmbientCapabilities=CAP_NET_ADMIN`, plus whatever narrow extras it turns out to need;
   - its socket is reachable only by the core's user, and it checks peer credentials;
   - the core and the web server hold no network capabilities.
6. **Plugins:** each HAL plugin is one more Varlink service in the HAL socket directory, under an interface namespaced by the plugin. The core plugin names the interfaces it needs. Who declares a hook, and how plugin firewall rules coexist with the HAL's, stay with [Grilling: the plugin architecture](https://github.com/aquamoth/wrenway/issues/31).
7. **Don't use** `cdylib` plugins. They mean lockstep rebuilds, no privilege split, and an unmaintained crate. **Don't use** WebAssembly for the HAL, because its sandbox has no netlink and no processes.

## Open questions for the prototype

These are for [Prototype: the HAL's hooks in Rust](https://github.com/aquamoth/wrenway/issues/30):

- **Boot.** How does the HAL get the last confirmed revision at boot when the core isn't up yet? Either the core applies it right after start, or the HAL reads a file the core writes.
- **Supervision.** If the HAL crashes, the core reconnects and re-applies every area. Declarative hooks make that safe, but the confirm window has to survive it.
- **Trait style.** Does `zlink`'s `&mut self` service style suit a HAL that converges several areas at once, or should each area be its own connection?
- **Granularity.** Is one Varlink interface per area too fine, or about right?
- **Upstream.** Report the connection reset on unknown methods to zlink.

## Experiments

All were built in a scratch directory with Rust 1.98.1 and cargo 1.98.1 on Linux, and are not in this repository.

### E1: `abi_stable` across a `cdylib` boundary

- **Setup.**
  - An interface crate `hal_iface` declares `#[sabi_trait] trait Hal` with one primitive method, `apply_firewall`, marked `#[sabi(last_prefix_field)]`.
  - In versions 1.1.0 and 2.0.0 it also has a defaulted feature method, `enforce_schedules`, returning `ROption::RNone`.
  - The root module exports a constructor.
  - Two HAL `cdylib`s: `hal_old`, built on 1.0.0, and `hal_new`, built on 1.1.0, which overrides `enforce_schedules`.
  - Three hosts, built on 1.0.0, 1.1.0 and 2.0.0. Everything uses `abi_stable` 0.11.3.
- **Results:**

| Host interface | HAL interface | Result |
| --- | --- | --- |
| 1.1.0 | 1.1.0 | loads; `apply_firewall` runs; "feature hook taken over: HAL enforces schedule:school-nights" |
| 1.1.0 | 1.0.0 | refused: "too many fields, Expected: 4, Found: 3" (the vtable) |
| 1.0.0 | 1.1.0 | loads; `apply_firewall` runs |
| 2.0.0 | 1.1.0 | refused: "incompatible package versions" |

- **A pitfall I hit first:** with interface versions 0.1.0 and 0.2.0, *both* directions were refused, because a `0.y` bump is breaking ([library_evolution.rs][abi-evolution]).
- **The refusal is printed as a long recursive layout dump**, hundreds of lines. A core would have to condense it into an error people can read.

### E2: a Varlink HAL with `zlink`

- **The mock HAL** is a process built with `zlink` 0.8.0 and tokio. It serves:
  - `org.wrenway.hal.Firewall1.Apply(desired)`, streaming `(step, done)` progress four times;
  - `org.wrenway.hal.Observe1.Observe()`, streaming a new-MAC event every 100 ms;
  - `org.wrenway.hal.Schedules1.Enforce(schedules)`.
- **The core** is a client built with `#[proxy]`. It calls `GetInfo`, checks the interfaces it was told to require, and chooses who enforces schedules. It then opens a second connection for `Observe`, runs `Apply` on the first, and reads three events.
- **Results.**
  - The handshake listed `Firewall1`, `Observe1`, `Schedules1` and `org.varlink.service`. Schedules were enforced by the HAL. Four progress replies arrived, the last with `done=true`, and then three observed events **[tested]**.
  - Requiring `Firewall2` gave "REFUSED: HAL lacks required hook interface org.wrenway.hal.Firewall2" and exit code 2 **[tested]**.
  - `varlinkctl info` and `varlinkctl introspect` (systemd 255) printed the service and the generated IDL. `varlinkctl call --more … Apply '{"desired":"rev-7"}'` printed four JSON replies **[tested]**.
  - Unknown methods, unknown interfaces and missing parameters reset the connection instead of returning Varlink errors. The server stayed up **[tested]**.
- **Snags:**
  - socket paths longer than `sun_path` (108 bytes) fail to bind;
  - `async_stream` streams must be boxed (`Box::pin`) to satisfy zlink's `Unpin` bound;
  - the client's `GetInfo` proxy needs the `idl-parse` feature.

### E3: a HAL in WIT

This package was parsed with `wit-parser` 0.263.0. It reports `hal` exporting `firewall` and `observe` and importing `base-schedules`, and `hal-with-schedules` exporting those plus `schedules` **[tested]**. I did not compile a guest component; the `wasm32-wasip2` target isn't installed.

```wit
package wrenway:hal@1.1.0;

@since(version = 1.0.0)
interface firewall {
    record progress { step: string, done: bool }
    apply: async func(desired: string) -> stream<progress>;
}

@since(version = 1.0.0)
interface observe {
    variant event { link-up(string), new-mac(string), drift(string) }
    events: async func() -> stream<event>;
}

/// Feature hook that a HAL may take over.
@since(version = 1.1.0)
interface schedules {
    enforce: func(schedules: string) -> result<_, string>;
}

/// The core's base implementation, offered to the HAL as an import.
@since(version = 1.1.0)
interface base-schedules {
    enforce: func(schedules: string) -> result<_, string>;
}

world hal {
    export firewall;
    export observe;
    import base-schedules;
}

/// No optional exports in WIT yet, so taking a feature over is a second world.
world hal-with-schedules {
    include hal;
    export schedules;
}
```

### E4: compiled-in traits

- **Async hooks.** A trait with `async fn apply_firewall` used as `Box<dyn Hal>` fails with E0038, "the trait `Hal` is not dyn compatible … because method `apply_firewall` is `async`" **[tested]**.
- **The working version.** Methods return `Pin<Box<dyn Future + Send>>`, and a feature hook is `fn schedules(&self) -> Option<&dyn Schedules> { None }`. A `Mock` HAL ran with "core base implementation enforces schedules", and a `Better` HAL with "hardware enforces school nights" **[tested]**.

## Sources

Rust reference ([rust-lang/reference@bcd62f3][ref-commit]):

[ref-commit]: https://github.com/rust-lang/reference/tree/bcd62f35e8bf480ec5b0fa569b6d12ea5924030c
[ref-layout]: https://github.com/rust-lang/reference/blob/bcd62f35e8bf480ec5b0fa569b6d12ea5924030c/src/type-layout.md?plain=1#L7-L8
[ref-vtable]: https://github.com/rust-lang/reference/blob/bcd62f35e8bf480ec5b0fa569b6d12ea5924030c/src/types/trait-object.md?plain=1#L53-L55
[ref-cdylib]: https://github.com/rust-lang/reference/blob/bcd62f35e8bf480ec5b0fa569b6d12ea5924030c/src/linkage.md?plain=1#L31-L32
[ref-dyn-async]: https://github.com/rust-lang/reference/blob/bcd62f35e8bf480ec5b0fa569b6d12ea5924030c/src/items/traits.md?plain=1#L87-L101

`abi_stable` (commit 9966b8f, the 0.11.3 release):

[abi-readme]: https://github.com/rodrimati1992/abi_stable_crates/blob/9966b8f0084fc768e3fb557bf81affea0b5868d8/readme.md?plain=1#L9-L22
[abi-readme-safety]: https://github.com/rodrimati1992/abi_stable_crates/blob/9966b8f0084fc768e3fb557bf81affea0b5868d8/readme.md?plain=1#L435-L447
[abi-readme-unload]: https://github.com/rodrimati1992/abi_stable_crates/blob/9966b8f0084fc768e3fb557bf81affea0b5868d8/readme.md?plain=1#L453-L457
[abi-extend]: https://github.com/rodrimati1992/abi_stable_crates/blob/9966b8f0084fc768e3fb557bf81affea0b5868d8/abi_stable/src/proc_macro_reexports/sabi_trait_attribute.rs#L71-L86
[abi-default]: https://github.com/rodrimati1992/abi_stable_crates/blob/9966b8f0084fc768e3fb557bf81affea0b5868d8/abi_stable/src/proc_macro_reexports/sabi_trait_attribute.rs#L223-L230
[abi-evolution]: https://github.com/rodrimati1992/abi_stable_crates/blob/9966b8f0084fc768e3fb557bf81affea0b5868d8/abi_stable/src/docs/library_evolution.rs#L13-L19
[abi-check]: https://github.com/rodrimati1992/abi_stable_crates/blob/9966b8f0084fc768e3fb557bf81affea0b5868d8/abi_stable/src/abi_stability/abi_checking.rs#L227-L241
[abi-leak]: https://github.com/rodrimati1992/abi_stable_crates/blob/9966b8f0084fc768e3fb557bf81affea0b5868d8/abi_stable/src/library/root_mod_trait.rs#L163-L176
[abi-crates]: https://crates.io/crates/abi_stable/0.11.3

`stabby` (commit 8bfa5cb):

[stabby-warn]: https://github.com/ZettaScaleLabs/stabby/blob/8bfa5cbead9c63a8ed9293eed5e5151d72f53733/README.md?plain=1#L4-L15
[stabby-canary]: https://github.com/ZettaScaleLabs/stabby/blob/8bfa5cbead9c63a8ed9293eed5e5151d72f53733/README.md?plain=1#L85-L114
[stabby-async]: https://github.com/ZettaScaleLabs/stabby/blob/8bfa5cbead9c63a8ed9293eed5e5151d72f53733/README.md?plain=1#L116-L121
[stabby-crates]: https://crates.io/crates/stabby/72.1.16

Bevy:

[bevy-11969]: https://github.com/bevyengine/bevy/issues/11969
[bevy-13080]: https://github.com/bevyengine/bevy/pull/13080
[bevy-14534]: https://github.com/bevyengine/bevy/pull/14534

Component model ([WebAssembly/component-model@6250899][cm-commit]), WASI and wasmtime v50.0.1:

[cm-commit]: https://github.com/WebAssembly/component-model/tree/6250899af9a71591dcfdb2500b41343c330623f9
[wit-gates]: https://github.com/WebAssembly/component-model/blob/6250899af9a71591dcfdb2500b41343c330623f9/design/mvp/WIT.md?plain=1#L1150-L1189
[wit-optional]: https://github.com/WebAssembly/component-model/blob/6250899af9a71591dcfdb2500b41343c330623f9/design/mvp/WIT.md?plain=1#L439-L443
[cm-async]: https://github.com/WebAssembly/component-model/blob/6250899af9a71591dcfdb2500b41343c330623f9/design/mvp/Explainer.md?plain=1#L50-L72
[wasi-releases]: https://github.com/WebAssembly/WASI/releases/tag/v0.3.0
[wasi-proposals]: https://github.com/WebAssembly/WASI/tree/v0.3.2/proposals
[wt-async]: https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/crates/wasmtime/src/config.rs#L1301-L1314
[wt-semver]: https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/crates/wasmtime/src/runtime/component/linker.rs#L26-L52

Zed v1.27.0:

[zed-range]: https://github.com/zed-industries/zed/blob/v1.27.0/crates/extension_host/src/wasm_host/wit.rs#L53-L70
[zed-dispatch]: https://github.com/zed-industries/zed/blob/v1.27.0/crates/extension_host/src/wasm_host/wit.rs#L94-L216
[zed-section]: https://github.com/zed-industries/zed/blob/v1.27.0/crates/extension_host/src/wasm_host.rs#L820-L843
[zed-caps]: https://github.com/zed-industries/zed/tree/v1.27.0/crates/extension/src/capabilities

proxy-wasm spec (commit bf6919b):

[pw-marker]: https://github.com/proxy-wasm/spec/blob/bf6919b429b2710dba581110a30a4639aa69fcda/abi-versions/v0.2.1/README.md?plain=1#L56-L64
[pw-features]: https://github.com/proxy-wasm/spec/blob/bf6919b429b2710dba581110a30a4639aa69fcda/abi-versions/vNEXT/registries/HOST_FEATURES.md

Varlink spec (varlink/varlink.github.io, commit d7d1f75):

[vl-more]: https://github.com/varlink/varlink.github.io/blob/d7d1f75da96827c3045c35fb8ae33fe8249fe7dd/Method-Call.md?plain=1#L20-L38
[vl-getinfo]: https://github.com/varlink/varlink.github.io/blob/d7d1f75da96827c3045c35fb8ae33fe8249fe7dd/Service.md?plain=1#L5-L20
[vl-version]: https://github.com/varlink/varlink.github.io/blob/d7d1f75da96827c3045c35fb8ae33fe8249fe7dd/FAQ.md?plain=1#L136-L145
[vl-extend]: https://github.com/varlink/varlink.github.io/blob/d7d1f75da96827c3045c35fb8ae33fe8249fe7dd/FAQ.md?plain=1#L147-L172
[vl-access]: https://github.com/varlink/varlink.github.io/blob/d7d1f75da96827c3045c35fb8ae33fe8249fe7dd/FAQ.md?plain=1#L190-L194

`zlink` 0.8.0 (tag `zlink-tokio-0.8.0`):

[zl-readme]: https://github.com/z-galaxy/zlink/blob/zlink-tokio-0.8.0/README.md?plain=1#L19-L52
[zl-multi]: https://github.com/z-galaxy/zlink/blob/zlink-tokio-0.8.0/book/src/service.md?plain=1#L102-L104
[zl-send]: https://github.com/z-galaxy/zlink/blob/zlink-tokio-0.8.0/book/src/service.md?plain=1#L106-L111
[zl-more]: https://github.com/z-galaxy/zlink/blob/zlink-tokio-0.8.0/book/src/service.md?plain=1#L195-L249
[zl-getinfo]: https://github.com/z-galaxy/zlink/blob/zlink-tokio-0.8.0/book/src/service.md?plain=1#L389-L415
[zl-notfound]: https://github.com/z-galaxy/zlink/blob/zlink-tokio-0.8.0/book/src/service.md?plain=1#L414-L415
[zl-conn]: https://github.com/z-galaxy/zlink/blob/zlink-tokio-0.8.0/book/src/client.md?plain=1#L174-L180
[zl-json]: https://github.com/z-galaxy/zlink/blob/zlink-tokio-0.8.0/book/src/design.md?plain=1#L108-L110
[zl-creds]: https://github.com/z-galaxy/zlink/blob/zlink-tokio-0.8.0/zlink/tests/peer_credentials.rs#L35-L50
[zl-crates]: https://crates.io/crates/zlink/0.8.0

systemd v257 and v262.2, Debian:

[sd-ambient]: https://github.com/systemd/systemd/blob/v257/man/systemd.exec.xml#L824-L840
[sd-bounding]: https://github.com/systemd/systemd/blob/v257/man/systemd.exec.xml#L787-L822
[sd-userdb]: https://github.com/systemd/systemd/blob/v257/docs/USER_GROUP_API.md?plain=1#L54-L66
[sd-news-varlinkctl]: https://github.com/systemd/systemd/blob/v262.2/NEWS#L6820
[deb-systemd]: https://packages.debian.org/trixie/systemd

gRPC, Cap'n Proto:

[tonic-readme]: https://github.com/hyperium/tonic/blob/v0.14.5/README.md?plain=1#L24-L32
[tonic-protoc]: https://github.com/hyperium/tonic/blob/v0.14.5/README.md?plain=1#L53-L55
[capnp-level]: https://github.com/capnproto/capnproto-rust/blob/5b866b0b1aafe1d3f878cf17ee57baac5b5c1f46/capnp-rpc/README.md?plain=1#L7

nushell 0.117.0, Tauri docs (commit 82b9083):

[nu-compat]: https://github.com/nushell/nushell/blob/0.117.0/crates/nu-plugin-protocol/src/protocol_info.rs#L31-L60
[nu-features]: https://github.com/nushell/nushell/blob/0.117.0/crates/nu-plugin-protocol/src/protocol_info.rs#L99-L113
[tauri-plugins]: https://github.com/tauri-apps/tauri-docs/blob/82b9083fea3fa2b6e539c8a74c3404a6c8513b5f/src/content/docs/develop/Plugins/index.mdx?plain=1#L25
[tauri-sidecar]: https://github.com/tauri-apps/tauri-docs/blob/82b9083fea3fa2b6e539c8a74c3404a6c8513b5f/src/content/docs/develop/sidecar.mdx?plain=1#L1-L10
