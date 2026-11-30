# Testing and the VM lab

How the system is tested, from unit tests to whole images in the VM lab, as settled by [Grilling: design the VM lab](https://github.com/aquamoth/wrenway/issues/17). The facts behind it are in [Research: a VM lab where agents test the appliance](https://github.com/aquamoth/wrenway/issues/14). Vocabulary is in [`CONTEXT.md`](../../CONTEXT.md).

## Principles

- **Fake everything a test isn't about.** Each test layer mocks as much as it can, so a test fails only because of the code it is for. Whole images show up only in smoke tests.
- **We can't test every combination.** What ships is a mix of OS, HAL, core and web UI. The layers below test each part on its own, and a smoke test covers only the images this project builds.
- **Everything runs on the developer's own computer.** No CI for now. It is thought about once there is something stable to run there.
- **Agents test without a human.** Every command has a meaningful exit code and leaves its results on disk, and nothing waits for a keypress.

## Test layers

| Layer | What is real | What is faked | Language |
|---|---|---|---|
| 1. Unit tests | one crate or module | the HAL (the **mock HAL**) and anything else it calls | Rust, TypeScript |
| 2. Core development | the core and its REST API and MCP server | the HAL: an agent answers hook calls and sends observations through the **agent-driven HAL**, and calls the core through REST or MCP from the other side | Rust; the agent drives it |
| 3. Web UI | the web UI | the core: a mock REST API made from the OpenAPI document, or the real core with the mock HAL or the hardware simulator | Playwright (TypeScript), plus manual testing |
| 4. HAL behaviour suite | one HAL on its real OS, in a VM | the core: the suite plays it over Varlink | Rust |
| 5. Smoke tests | a whole image, unchanged | the world outside the box: ISP, clients, cables, power | Playwright (TypeScript) |

Only layers 4 and 5 need the VM lab.

- **The behaviour suite** boots a lab mkosi profile that has the OS and the HAL but no core and no web UI. The HAL's socket is forwarded to the host over virtio-vsock, and the suite runs on the host as the core. It calls the hooks and checks the effects as real traffic from client namespaces, such as a reachability matrix per access group. Every HAL passes it, a third party's included: that is how a HAL proves itself.
- **Smoke tests** boot the shipped image of each platform this project builds, unchanged. For now that is Debian 13 with the two-NIC x86 HAL. Nothing test-only goes inside it. Time is set only from outside: the VM's RTC start time, and a fake NTP server that can jump. Updates, trial boots and fallback are exercised the same way, from an update server in the fake internet and power cycles.
- **An agent explores first, then writes it down.** The agent drives the simulated devices with the lab tool and instructs and probes the router through REST. Once a path works, it writes that path as a scripted test anyone can rerun.

## The VM lab

- **The lab tool** is our own thin tool in Rust. It boots images in plain QEMU/KVM, with no libvirt, Vagrant or containerlab.
- **One lab instance** lives in one unprivileged user and network namespace. Each appliance port is a bridge, and each VM NIC is a tap on it. Nothing is bridged to the host's real network, and the instance disappears when its namespace ends. Instances have names, so several agents can run side by side. Each boots from a read-only base image with a copy-on-write overlay that is thrown away afterwards.
- **The simulated ISP** is a namespace with DHCPv4 and a fake internet (DNS, HTTP, NTP, an update server), so tests are offline by default. A real upstream is optional. An outage is cut on the ISP side, and a cable pull is QMP `set_link`.
- **Clients** are network namespaces, each with its own MAC address, VLAN tag and DHCP lease, one per access group on a trunk. A client VM is used only when a test needs another kernel.
- **The test browser** trusts the appliance's self-signed certificate by its pinned fingerprint, never by ignoring certificate errors.
- **The command line** is the same for a person and an agent: `lab up <topology> [--name]`, `lab exec <node> -- <command>`, `lab shell <node>`, `lab cable <port> up|down`, `lab power cycle`, `lab test <spec>`, `lab down`.
- **Results** go to one directory per run: a JSON summary, JUnit XML, Playwright traces, the serial console log of each VM, a pcap per bridge and the appliance's journal.

## The hardware simulator

The fast inner loop, settled by [Grilling: a hardware simulator for developing the web UI](https://github.com/aquamoth/wrenway/issues/25). The VM lab stays the slow, truthful one.

- **A stand-in HAL.** A program of its own on the HAL's Varlink socket, so the real core, REST API and web UI run on top of it. It is the agent-driven HAL and the CLI HAL in one: an agent drives it through its interface, a person through its command line, with the same commands.
- **Linux and Windows.** On Windows the core and the simulator talk over loopback TCP, since `zlink` ships only a Unix socket transport. Its core crate, without its `std` feature (which passes file descriptors, and builds only on Unix), takes a transport of our own: `Endpoint` in `crates/hal/src/varlink/transport.rs`, a Unix socket or TCP on the loopback, chosen on the command line, and the same code on both platforms, so Linux tests both (issue #38).
- **Built in lockstep with the tests.** It gains a state, a timeout or an event only when a test needs it, hard-coded where that is simplest. Nothing is built ahead: no general world model, no catalogue of scenarios, no panel, no seed data.
- **Devices are data it reports**: leases, hardware addresses and IP addresses. There are no device simulators. A request is tied to a simulated device the way the appliance ties it to a real one, by its source address ([issue #45](https://github.com/aquamoth/wrenway/issues/45)): the simulator leases its devices addresses on the computer's loopback, and `wrenway-sim browse` opens a port that carries a browser's connections on to the core from its device's address. The core has no mechanism of its own for it, so two browsers on one computer are two devices with nothing in an image that lets a client pick its identity. How it works: "Which device a request comes from" in [`development.md`](../development.md).
- **Switches and access points** answer the core's scan the way real ones do, over SNMP ([issue #48](https://github.com/aquamoth/wrenway/issues/48)): `wrenway-sim snmp` starts one answering from an address of its own on the computer's loopback, on an unprivileged port (the core's `--snmp-port`; real hardware uses 161), so the core's scan is the code that runs on the appliance, with nothing of the simulator's in it. It answers only what the scan reads (the system group and the interface table), which is also what the check of one set up by hand reads ([#49](https://github.com/aquamoth/wrenway/issues/49)); restarting the simulator stops it answering, as an unplugged switch. LLDP waits for real hardware, since it is layer 2. Adoption plugins are built against real switches; the behaviour recorded from a real switch then becomes a shallow mock for regression tests.
- **Never in an image.** It is a separate program, built only for development.

## Topologies

A **topology** is a small TOML file: the appliance and its ports, the ISP and the port it plugs into, clients with their port, VLAN and MAC address, and reported switches with their hand-made port configuration. Test steps are code that names a topology. Addresses in topologies are documentation ranges such as `192.0.2.0/24` and `198.51.100.0/24`.

Lab v1 ships three:

1. **`two-nic`**: a box with two NICs and no Wi-Fi. The ISP is on one port and clients are on the other, on access and trunk ports.
2. **`two-nic-switch`**: the same, plus a **reported** switch that can do VLANs. A namespace stands in for it: a VLAN-filtering bridge with `lldpd` and `snmpd`, so the appliance can discover it and read its status and counters.
3. **`one-nic-switch`**: a box with one NIC on a trunk into a reported switch that can do VLANs, carrying the WAN and the LAN on separate VLANs.

The format leaves room for switches and access points as nodes of their own.

## One suite, three backends

Scenarios talk to a **testbed** interface and never to QEMU: ports, the ISP (attach, cut), clients, cables, power, the console and the appliance's API.

- **The VM backend** is the lab above.
- **The hardware backend** runs the same scenarios on a real bench. A testbed file maps the appliance's ports to host NICs or to VLANs on a trunk, and names a switched outlet for power and USB serial for the console. It is started by hand with `lab test --backend hw`.
- **The hardware simulator** ([Grilling: a hardware simulator for developing the web UI](https://github.com/aquamoth/wrenway/issues/25)) can be the third backend for scenarios that touch only the web UI and the REST API. Its events (a cable pull, an ISP cut, a new device) come through the same interface.

Each scenario says what it needs. Traffic checks need the VM or the hardware, and are skipped on the simulator.

## Not in lab v1

- **Wi-Fi.** On-board Wi-Fi needs `mac80211_hwsim` and `vwifi-client` in a lab image profile, and Wi-Fi clients in small client VMs. The first-release box has its Wi-Fi off.
- **Adoption.** OpenWrt VMs as access points, and a stand-in for a managed switch (MikroTik's CHR is a candidate), come with the adoption work.
- **CI.**

## Measurements handed to the Debian HAL

These come from the research and belong to the Debian HAL's follow-up, run in the lab once it exists:

- what Unbound's per-group logging costs;
- the systemd confinement of an OS component in its own network namespace;
- whether QEMU's `igb` model reports carrier loss on `set_link`, or the lab stays on `virtio-net`.
- what HTB's rate limits per device cost in CPU on the alpha's box;
- connection tracking in the bridge table between served ports;
- the nftables redirect of a group's DNS to its Unbound listener, end to end;
- the HAL's DHCP probe on bridged ports;
- the mechanisms the research tested only on a newer kernel, on trixie's own 6.12 ([`research/debian-hal-mechanisms`](https://github.com/aquamoth/wrenway/blob/research/debian-hal-mechanisms/docs/research/debian-hal-mechanisms.md), [`research/dns-resolver-and-dnsmasq`](https://github.com/aquamoth/wrenway/blob/research/dns-resolver-and-dnsmasq/docs/research/dns-resolver-and-dnsmasq.md)).
