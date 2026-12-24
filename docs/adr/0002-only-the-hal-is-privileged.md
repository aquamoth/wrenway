# Only the HAL is privileged

The HAL is the only privileged part of the appliance. It runs as a process of its own, one per hardware model, and the core talks to it over one Varlink socket with one contract version. The core, the web server and every plugin service run unprivileged, and no plugin talks to the HAL: a plugin asks the core, and the core hands the HAL the new desired state. The HAL holds no business logic and keeps no state between boots. It also installs plugins' OS components and runs their daemons; a daemon that needs network powers runs in its own network namespace, so it can't touch the box's own firewall. We chose this because a firewall must not fail when a plugin does, and because any process with `CAP_NET_ADMIN` in the box's own namespace can flush the whole firewall (tested in [Research: OPNsense and pfSense plugins against the proposed plugin architecture](https://github.com/aquamoth/wrenway/issues/32)).

_Note, 2026-12-23:_ a plugin is now one unprivileged service in a root folder of its own, with no "OS component" beside it ([ADR 0017](0017-a-plugin-runs-in-a-root-folder-of-its-own.md)). The HAL unpacks it onto `/var`, so its files and data are what the HAL does keep between boots.

## Considered options

- **The HAL as Rust code compiled into the core:** the simplest, but the core would then need root, and a bug anywhere in the web server or the API would run with it.
- **HALs as Rust dynamic libraries:** they force lockstep rebuilds with the core and share its privileges, so they buy nothing over compiled-in code ([Research: swappable HAL implementations in Rust](https://github.com/aquamoth/wrenway/issues/28)).
- **HALs or plugins as WebAssembly:** isolated, but they can't reach netlink or run the platform's tools.
- **A privileged half for each plugin** (a "HAL plugin" next to the HAL): every such half could flush the firewall, so one bad plugin could open or close the whole network.
- **OS components writing their own firewall rules**, as Tailscale does on an ordinary Linux box: their rules lose to the HAL's `drop` (tested), and the HAL and the component would fight over the firewall.
- **One version per area of the contract:** it lets areas change separately, but the HAL ships with the core and implements every area anyway. Capability facts already cover what a HAL can't do.
- **A HAL that keeps the last confirmed state for boot**, by reading a file the core writes or by a commit hook: the box could route before the core is up, but there would be two sources of truth.

## Consequences

- The appliance has one privileged process to audit. It must stay small and free of business logic, and every new kernel feature (intrusion prevention, runtime sets, ways in from the internet) becomes a hook the core declares, not plugin code with privileges.
- Plugin services, which come from other developers, can crash or misbehave without taking the firewall down. A plugin that truly needs privileges isn't possible in the first version. Allowing one later, with extra warnings for the owner at install time, needs a new decision.
- Tailscale and similar software run in a network namespace of their own, which the HAL connects to the box like any other network. Each plugin needing network powers therefore needs a HAL that can create and wire namespaces.
  _Note, 2026-12-24:_ Tailscale doesn't: its program runs without a network device and makes ordinary connections, so its plugin ([`docs/plugins/tailscale.md`](../plugins/tailscale.md)) has no network powers and no namespace. This stands for software that carries whole networks' traffic.
- The appliance boots closed and routes nothing until the core is up and has handed the HAL its intent. Every boot has a few seconds without routing, and a crashed core means a restart.
- Varlink adds a hop to every hook call, and each call needs a time limit and a way to recover when the HAL restarts.
- The details are in [`docs/design/hal.md`](../design/hal.md).

_Note, 2026-12-02:_ two image units do what the HAL's own sandbox may not, each started by the HAL through PID 1 when the core asks, and each bounded to its task: the factory reset's (`wrenway-factory-reset.service`, no capabilities, writing only the lease file's and the journal's directories) and the install's (`wrenway-install.service`, [#121](https://github.com/aquamoth/wrenway/issues/121)), which erases and lays out a disk: root with only the capabilities that needs, no new privileges, a read-only system but for its own working directory and the firmware's variables, and no network. They are the HAL's units, not new privileged parts: nothing else starts them. The details are in [`docs/design/hal.md`](../design/hal.md).

_Note, 2026-12-09:_ the HAL makes its first network namespace of its own, `wrenway-probe`, to reach switches at their factory address without the LAN's own stack ever holding that subnet ([#213](https://github.com/aquamoth/wrenway/issues/213)). Making and entering a namespace needs `CAP_SYS_ADMIN`, so the HAL's unit now has it, with `RestrictNamespaces=net` (no other kind of namespace) and its system call filter still refusing `mount`. The details are in [`docs/design/hal.md`](../design/hal.md), "Devices at a factory address". The owner accepted it on 2026-12-10 ([#220](https://github.com/aquamoth/wrenway/issues/220)).

_Note, 2026-12-24:_ `wrenway-plugins.service` is another such unit, for the plugins ([ADR 0017](0017-a-plugin-runs-in-a-root-folder-of-its-own.md)): it unpacks a plugin's signed file, checks one and erases one, as root with `CAP_DAC_OVERRIDE` alone, no network, and writing only the plugins' store. The factory reset's now deletes the plugins too, for which it has that capability and `CAP_FOWNER`, and writes `/var/lib`.
