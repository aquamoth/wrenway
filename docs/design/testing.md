# Testing

How the system is tested, from unit tests to whole images, as settled by [Grilling: design the VM lab](https://github.com/aquamoth/wrenway/issues/17) and narrowed for the alpha by [Grilling: the smallest VM lab v1 for the alpha](https://github.com/aquamoth/wrenway/issues/72). The facts behind it are in [Research: a VM lab where agents test the appliance](https://github.com/aquamoth/wrenway/issues/14). Vocabulary is in [`CONTEXT.md`](../../CONTEXT.md).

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
| 4. HAL behaviour suite | one HAL with its platform's real packages, in containers of that OS | the core: the suite plays it over Varlink | Rust |
| 5. Smoke tests (not before map 4) | a whole image, unchanged | the world outside the box: ISP, clients, cables, power | Playwright (TypeScript) |

**No layer runs in a VM for the alpha** ([Grilling: the smallest VM lab v1 for the alpha](https://github.com/aquamoth/wrenway/issues/72)):
- The core is tested against the hardware simulator, and the HAL's components in containers.
- The whole image is tried by hand in the hands-on lab ([Grilling: the hands-on lab for the alpha](https://github.com/aquamoth/wrenway/issues/75)) and on the alpha's box.
- Scripted VM tests wait for map 4. Updates, trial boots, fallback and power loss are where they pay off.

- **The behaviour suite** runs the HAL in containers of its platform's OS (`debian:trixie` for the first), with the exact packages the image ships, on the developer's own kernel.
  - It tests each component of the HAL against the real tool: networkd in a container running systemd, nftables, tc, dnsmasq and Unbound.
  - It plays the core over the HAL's Varlink socket, and checks the effects as real traffic between namespaces, such as a reachability matrix per access group.
  - What only the platform's own kernel shows comes out in the hands-on lab and on real hardware.
  - Every HAL passes it, a third party's included: that is how a HAL proves itself.
- **Smoke tests**, if map 4 takes them up, boot the shipped image of each platform this project builds, unchanged. For now that is Debian 13 with the two-NIC x86 HAL. Nothing test-only goes inside it. Time is set only from outside: the VM's RTC start time, and a fake NTP server that can jump. Updates, trial boots and fallback are exercised the same way, from an update server in the fake internet and power cycles.
- **An agent explores first, then writes it down.** The agent drives the simulated devices with the lab tool and instructs and probes the router through REST. Once a path works, it writes that path as a scripted test anyone can rerun.

## The behaviour suite, as built

From [Research: the behaviour suite in containers](https://github.com/aquamoth/wrenway/issues/76) and the PRD of map 3 ([#80](https://github.com/aquamoth/wrenway/issues/80)); the first slice is [#86](https://github.com/aquamoth/wrenway/issues/86). How to run it and where its parts go are in [`development.md`](../development.md).

- **A crate of its own**, `crates/behaviour`, run on the host by `cargo xtask test behaviour`, after `rust`, on Linux only. Its tests are one module per area of the contract, each written when the HAL gets that area. So far: contract and restarts, the clock, networks, DHCP, reachability, the black hole, internet off, rate limits, the resolver (a standing rule, with `router.local`), observations (so far each port's internet check), and drift (each area changed behind the HAL's back, put back and reported; the tests that need not wait for the HAL's 30-second readback have the HAL read back every 2 s, through `WRENWAY_HAL_READ_BACK_EVERY` in a drop-in the image never ships).
- **One container per test**, so tests run in parallel, and so do several checkouts. Rootless podman runs `debian:trixie`, pinned by digest, with systemd as PID 1 and no outside network (`--network none`). `NET_ADMIN`, `NET_RAW` and `SYS_ADMIN` are held only in the container's user namespace. A container boots in about a second.
- **Only so many containers at once.** Every container's systemd takes inotify instances from the user's own limit (`fs.inotify.max_user_instances`, often 128), and a container that gets none stops at boot. So the preflight counts the user's free instances, allows one container per 12 of them (at least one), and the run's log says how many; the other tests wait their turn. Raising the limit (`sudo sysctl fs.inotify.max_user_instances=1024`) lets more run at once.
- **The image** comes from `crates/behaviour/container/Containerfile`:
  - the shipped image's package list (`image/mkosi.conf.d/packages.conf`), installed without recommends, as mkosi installs it;
  - the image's own files (`image/mkosi.extra/`: the HAL's units, its group, networkd's run directory, Unbound's drop-in, avahi-daemon's configuration, `resolv.conf`), but not those only a booted appliance needs (`image/image.extra/`: the closed ruleset, the core, the presets, the sysctls from boot, which the suite leaves the HAL to set);
  - the testbed's tools, which never go in the image (so far `socat`, `tcpdump`, `busybox` for its DHCP client, and `iperf3` for throughput);
  - dnsmasq's program moved out of the host's AppArmor profile's way (see "Found along the way");
  - the suite's port table, which names the veths.

  Its tag is a hash of all of that, so it is built again only when something in it changes. Only that build reaches the internet. The run's log lists the package versions and the host's kernel.
- **The HAL** runs under its own units, as on the image: socket-activated, `Type=notify` with the watchdog, and the whole sandbox of `wrenway-hal.service`. On the developer's 7.0 kernel all of that sandbox, `PrivateDevices=`, `SystemCallFilter=` and `MemoryDenyWriteExecute=` included, held in rootless podman. The HAL is built on the host and bind-mounted in. That works while the host's glibc is no newer than trixie's 2.41, which the preflight checks; a newer host would need the HAL built in a trixie container, as `cargo xtask image` builds it, which the suite doesn't do yet.
- **The box** is the container's network namespace. Its ports are veths `wp1` to `wp3`, which the suite's port table names. The far end of each waits unplugged in a namespace of its own until something is plugged in. A client is a namespace with a fixed hardware address, plugged into a port or into an unmanaged switch (a namespace with a plain bridge) on one, and either a fixed IP address or one it asks the box for by DHCP (busybox's `udhcpc`). The ISP is a namespace with a DHCP server (dnsmasq, two-minute leases) and the fake internet behind it, `203.0.113.10`, whose port 7 answers each line with the address it came from, so a test sees what NAT did; it can be moved to another port, or unplugged and plugged back, as a modem that restarts. Behind it are two DNS servers, `198.51.100.53` and `198.51.100.54`, each answering every name under `example.com` with an address of its own for ten minutes, so a test tells which server a lookup reached and whether a cache answered; its DHCP server names the first until a test has it name the other. Both also answer the internet check's host, `github.com`, with `203.0.113.10`, which serves HTTPS with a certificate from a test CA the suite makes with `rcgen` once per run. The CA goes into the container's trust store, never the image's, so the HAL verifies against the OS trust store as it does on the box. A test can serve a certificate no store knows instead, as a captive upstream does, or stop HTTPS. Like a real one, the ISP answers ARP only for its addresses on the cable, so a box that took the internet for on-link wouldn't reach it. A dead modem is a second namespace with DHCP and DNS and nothing behind it. Another router (`old-router`, at `192.0.2.1`) is a namespace with a DHCP server of its own and a lease file, which shows whether the box ever asked it for a lease. A client that asks for its address by DHCP takes the router the lease names as its default route too. A client looks names up through the testbed (`look_up`, `look_up_with_ttl`, `look_up_mdns`), which sends a query with `socat` and reads the answer, with its TTLs, from whichever address it comes, as an mDNS responder answers from its own. Namespaces are entered with `nsenter`, never `ip netns exec`.
- **Playing the core:** `VarlinkHal`, the core's own client, over the socket in a bind-mounted directory, with the core's 10-second limit on each call. Every call and observation is recorded.
- **The checks** are real traffic and the observation stream, never the HAL's OS state, so the suite stays valid for any HAL. A drift is checked by its `area` and `repaired`, never by its `detail`, which is the HAL's own words. What a test does behind the HAL's back (a hand edit of the firewall, a daemon stopped) and the box's LAN hardware address are the one part of the testbed that knows the Debian HAL's OS, `testbed/debian_hal.rs`; a third-party HAL supplies its own. Reachability is probed many at once, in one `podman exec`: a TCP connection, a DNS query or a UDP datagram, answered or not within a second. A refusal is an answer, since only something that let the probe through can refuse it, so a peer needs nothing listening. The box sends its ICMP errors unthrottled in the testbed (`icmp_ratelimit=0`), so a refused UDP probe is never taken for silence. A restart test applies the networks area first, so it has traffic to keep. Throughput is TCP with iperf3 between clients and the fake internet (an iperf3 server per client, all measured at once), over three seconds after one to get going; since tests share the computer, the margins are wide: a throttled device measures under 1.3 times its limit, two throttled at once more than 1.3 times one limit together (each has its own), and a free one at least 8 times any limit (veths give gigabits).
- **A failing test** leaves its calls, observations, journal, the `nft`, `tc` and `ip` listings of every namespace, networkd's view and files, the HAL's runtime directory (dnsmasq's and Unbound's configuration), what Unbound reports, the lease file and a pcap of the box in `test-results/behaviour/<module>/<test>/`. With `WRENWAY_BEHAVIOUR_KEEP=1` its container is kept for a look.
- **A missing prerequisite** (podman, `newuidmap`, a subordinate ID range, cgroup v2 with delegation, a glibc newer than trixie's) fails the suite with what to run. A skip would let a HAL change pass untested.
- **Clock jumps are left out**: setting the clock needs `CAP_SYS_TIME` on the host, and timesyncd doesn't run in a container. The clock module checks `Now` against the host's clock and that an alarm goes off once. The internet off module checks that a group's internet comes back at its `until` with no call. How the Debian HAL handles a jump, for the alarm and for internet off, is unit-tested with a timer of the tests' own; the real jump (`date -s` on the debug console, then NTP stepping back) is checked by hand in the lab.
- **Found along the way:** Unbound's stock configuration fails in the container, since `dns-root-data` isn't installed without recommends; the image's drop-in skips the unit until the HAL has written its own file, which validates nothing. The host's profile for avahi-daemon confines the container's too, and systemd can't stop or restart it there, so its configuration is the image's alone, read at boot. `dig` drops an mDNS responder's answer, which comes from the responder's address, not the group it was asked at, hence the testbed's own lookups. The host's `rp_filter=2` leaks into the container's namespace, as the research found. The kernel logs nothing from a network namespace other than the first (`nf_log_all_netns=0`), so what the setup group and the black hole drop is logged on the box and in the lab, never in the container: the suite checks the log rules load, and the logs are checked by hand. The host's AppArmor profile for dnsmasq (Ubuntu's, attached by the path `/usr/{bin,sbin}/dnsmasq`) confines the container's dnsmasq too: it refuses a configuration in `/run/wrenway-hal`, and it lets no signal from the container's systemd through, so a dnsmasq unit couldn't be started, stopped or restarted there. A profile attaches by the program's real path, so the Containerfile moves the program to `/usr/lib/wrenway-testbed/dnsmasq` and leaves `/usr/sbin/dnsmasq` as a link to it: the units run it as the image does, and the profile no longer matches. Before it offers an address for the first time, dnsmasq pings it and waits three seconds for an answer, so a client waits nine seconds for an offer. The bridge table's `ct` rules load the bridge's connection tracking (`nf_conntrack_bridge`), which then tracks every connection from a served port, and the inet table's marks, filters and NAT out of the WAN still work on them. networkd leaves a port that leaves the bridge on `networkctl reload` unmanaged until it is reconfigured, so the HAL reconfigures each link whose file changed. `ActivationPolicy=always-up` implies `IgnoreCarrierLoss=yes`, which would keep a lease after its cable is pulled, so ports with a DHCP client are only brought up. A frame on a bridged port reaches an `ETH_P_ALL` socket before the bridge takes it, as the research said, so the probe sees another router's offers there; the box's own dnsmasq sends offers on the bridge too, which go out of the ports, so the probe tells them apart.

## The VM lab (deferred to map 4)

This section and the next three ("Topologies", "One suite, three backends" and "Not in lab v1") are the design from [Grilling: design the VM lab](https://github.com/aquamoth/wrenway/issues/17), for scripted tests of whole images.
- [Grilling: the smallest VM lab v1 for the alpha](https://github.com/aquamoth/wrenway/issues/72) took it out of the alpha. Map 4 takes it up or drops it.
- The hands-on lab, for trying the router by hand with real internet, is a separate thing: [Grilling: the hands-on lab for the alpha](https://github.com/aquamoth/wrenway/issues/75).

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

## Checked by hand on the image

The image ([#101](https://github.com/aquamoth/wrenway/issues/101)), both profiles, booted in QEMU/KVM (`q35`, OVMF, two virtio-net ports, a 20 GiB disk) on the developer's computer, as "The image" in [`development.md`](../development.md) shows:

- **The layout:** dm-verity checks `/usr` (`/dev/mapper/usr`, `CRYPT-VERITY`), `/usr` and `/etc` are read-only, root is a tmpfs, and systemd-repart grew `/var` from 512 MiB to its 16 GiB cap at first boot, `systemd-growfs` its file system with it.
- **It boots closed:** `nft list ruleset` shows only the closed ruleset until the HAL converges, and no unit fails.
- **The process setup:** the core, a dynamic user, reaches the HAL's `root:wrenway-hal 0660` socket through its group; its first connection starts the HAL, which finds both ports and answers the handshake; the core's state directory on `/var` holds the store and the certificate. The HAL's whole sandbox, `SystemCallFilter=` and `MemoryDenyWriteExecute=` included, holds on trixie's 6.12 kernel, and so does the core's: with the networks area the HAL writes networkd's files and makes the bridge `lan`, sets its sysctls, adds its routing rules, loads its nftables ruleset in place of the closed one and starts Unbound through PID 1, all without polkitd; each port takes a lease from QEMU's user network. `tc` isn't run there yet; it comes with its area.
- **The debug profile's sshd** starts when the HAL makes the bridge, and listens only on it (`*%lan:22`).
- **No login on the shipped image:** no getty starts and no login prompt appears on the console; `/bin/login` and sshd aren't installed. The debug profile logs in as root on the serial console with no password.
- **The machine ID** is the VM's SMBIOS UUID, so it stays the same from boot to boot.

## Checked by hand in the hands-on lab

The lab ([#102](https://github.com/aquamoth/wrenway/issues/102)), as "The hands-on lab" in [`development.md`](../development.md) runs it, on the developer's computer (Ubuntu 24.04, kernel 7.0, QEMU 8.2.2, passt 2024-02), with both profiles:

- **No root:** pasta's namespace, the bridges and taps in it, the ISP's NAT and dnsmasq, and both QEMUs with KVM run as the developer's user.
- **The ports:** the HAL finds `1 = enp1s0, 2 = enp2s0`, port 1 on the ISP's bridge, as one PCIe root port per NIC gives.
- **The WAN:** the box takes its lease on port 1 from the ISP, and its internet check (DNS and HTTPS to `github.com`) passes within a second of it.
- **pasta's stray packet:** passt 2024-02 sends a window update without the ACK flag on a new connection. Connection tracking in the namespace takes it for invalid, so it isn't translated back, and the namespace answers it with a reset that kills the box's connection: the internet check never passed. The lab drops invalid packets from pasta.
- **The client:** Xfce logs in by itself, and Firefox opens the doorway at `http://router.local/` (mDNS). HTTP and HTTPS reach the core, `ssh router.local` (debug profile) logs in as root with the lab's key through the HAL's `--ssh` rule, and the window closes and opens again with the client running on.
- **Persistence:** a file in the client's home, the box's store, certificate and journal (with the same machine ID) survive `lab down` and `lab up`; a new build of the image starts the box's disk again.
- **`lab down`** shuts both machines down by their power buttons in a few seconds. With both QEMUs stopped (`SIGSTOP`), it kills the namespace after its timeouts, and nothing is left.
- **Cables** ([#103](https://github.com/aquamoth/wrenway/issues/103)), on the debug profile: `lab cable 1 down` drops the carrier on `enp1s0` at once (`NO-CARRIER`; networkd logs "Lost carrier" and drops the WAN lease), and `up` brings it back: networkd takes the lease again within a second, and the HAL's internet check passes again. So virtio-net reports a cable pull to a booted Debian 13 guest, as the research read from the source, and the lab stays on it.
- **The ISP moved:** `lab isp 2` drops the carrier on both ports for a second; the box takes a lease on `enp2s0` from the ISP, and its internet check passes there (before Activate). `lab isp 1` puts the cables back, and a pulled cable stays pulled across the move.
- **`lab reset`** under a running lab shuts the box down in a couple of seconds, writes its disk again, and starts it: systemd says "Detected first boot", repart grows `/var` again, a file left in `/var` is gone, and the certificate is a new one. The client runs on.
- **End to end, first boot** (debug profile, once every area converged on the Debian HAL): the core starts the HAL and hands it every area with no refusal and no error in the journal. Both ports start in the bridge, the HAL's probe finds the ISP on port 1, and the core takes port 1 out as the WAN: its lease and internet check come within a few seconds of boot. Unbound forwards to the ISP, `wrenway-dnsmasq` serves the LAN, and the ruleset is the HAL's (`inet`, `bridge` and `netdev` tables). The client takes its lease from the box; before the password every name resolves to the box (the captive view, TTL 0), and plain HTTP to any name, `http://router.local/` included, is the doorway; HTTPS answers with the self-signed certificate (`CN=router.local`), and the client reaches nothing past the box (logged as `wrenway setup dropped`). Saving the password over the REST API (`POST /api/v1/accounts`) puts the client in Home, and it resolves real names and reaches the internet; `POST /api/v1/setup/activate` makes revision 1. A second device after Activate (a macvlan with its own hardware address in a network namespace on the client, with networkd's DHCP client in it) takes a lease and lands in Untrusted, and reaches the internet. Moved to Visitors it reaches the internet but not the web UI, to Home both; paused, or in the black hole, nothing (logged as `wrenway black_hole:`). After a reboot the box hands every area again, keeps both leases, and takes the WAN on port 1 straight away.
- **A throttled download from the internet collapses, the lab's fault, not the HAL's:** a device in Untrusted (1 Mbit/s each way) got 113 KB in 8 s from `speed.cloudflare.com`, while its class on `lan` sent 1.6 MB and its fq_codel leaf dropped 27 000 packets, 15 000 of them at its 10 240-packet limit. pasta's TCP translation has no congestion control towards the namespace: it sends as much as the receiver's window lets it, and on two duplicate ACKs all of it again (no SACK; the design notes atop passt's `tcp.c`), so behind a bottleneck the queue fills and nearly all that crosses is resent. From a sender with congestion control, the namespace's own TCP stack at `203.0.113.1`, the same device measured 990 kbit/s steady (tc's byte counters over 16 s) and 760 kbit/s over 10 s with slow start, and an unthrottled one 8 Gbit/s. GRO hands the class super-packets of up to 19 682 bytes (13 segments), and the rate holds. So the lab's ISP serves a speed test (`development.md`).
- **mkosi without root loses ownership.** mkosi v26, run without root, maps only the developer's user into its sandbox, so every file in the image belongs to root: a package's own user owns nothing. The client fixes what it needs at boot (`lab/client/mkosi.extra/usr/lib/tmpfiles.d/lab-client.conf`). The box's image has the same: nothing in it was seen to break, but `/usr/lib/dbus-1.0/dbus-daemon-launch-helper`, for one, is `root:root` and not `root:messagebus`.

## The owner's run in the lab

The owner tried the alpha by hand ([#104](https://github.com/aquamoth/wrenway/issues/104)), on the debug image built from `86269b1`, from a remote desktop on the lab's client. A second device, "phone", was a macvlan with its own hardware address on the client, and a loop of `curl` showed each second whether it reached the internet.

- **First boot to Activate** works through the web UI: the doorway, the certificate warning, the check page (internet on port 1 within seconds), the password, the scan, the devices and Activate. The page switches to the daily view with no restart.
- **Firefox keeps a name it looked up during setup for about a minute** after the password, though the box answers with TTL 0. Firefox's own DNS cache ignores TTL; the box resolves the real address at once. A browser effect, not the box's.
- **Pause and resume**, of a device and of its group: the device is cut off, and back, within about a second each way, and Home stays online throughout.
- **A schedule** turns its group's internet off at its first minute, and the HAL's own timer turns it back on at its last minute, at `hh:mm:00.000`, with no call from the core. Home stays online.
- **Promoting a device** from Untrusted to Visitors keeps its internet; it can't reach the web UI there.
- **A risky change:** a rollback from History is confirmed by the page that made it within a fraction of a second. A rollback made with no page open (over the REST API from the client's terminal) reverts about 90 seconds later ("Reverted revision 12: nobody confirmed it"), and the device is back in its group.
- **A hand edit of the firewall** (`nft flush ruleset` over the debug profile's SSH) is put back within a second, and the core logs the `drift` as a warning.
- **A crashed core** (`systemctl kill -s KILL wrenway-core`) reboots the box (`FailureAction=reboot`). The box boots closed: the phone lost the internet for about 7 seconds, then everything was back as it was, with its groups, its schedule and its History.
- **The process setup on trixie's 6.12:** no polkitd; the HAL runs as root with only `cap_net_admin` and `cap_net_raw`, under `ProtectSystem=strict`; the core is a dynamic user in `wrenway-hal`; the socket is `root:wrenway-hal 0660`; no seccomp or permission denial in the journal.
- **`ManageForeignRoutingPolicyRules=no`:** the HAL's rules (1000, 1001, 1101) and the bridge's ports survive a restart of networkd.
- **A clock jump:** `date -s "+2 hours"` on the box, then timesyncd stepped it back within 20 seconds; nothing broke.
- **The netdev egress hook** loads on 6.12: the black hole's per-port egress chains are in the ruleset. The setup group's dropped traffic reaches the kernel log as `wrenway setup dropped:`.
- **Not tried in the lab:** the netdev chain lost on a USB replug (the lab's NICs are virtio), which waits for the box ([#105](https://github.com/aquamoth/wrenway/issues/105)).
- **What the run changed:** the device sheet grays out the moves that would cut off the owner's own device, with the reason as a tooltip, in place of an error over its Done; the confirm window's banner shows its outcome for a few seconds, and pauses while hovered (WCAG 2.2.1); History numbers its rows; the doorway says "Open your router" after Activate; the Home tab's tile and the Family page say "Family", not "Family Wi-Fi"; the page says when it can't reach the router; the HAL logs a clock jump.

## Measurements handed to the Debian HAL

These come from the research and belong to the Debian HAL's follow-up. They are run in the behaviour suite's containers where the host's kernel will do, and otherwise in the hands-on lab or on the alpha's box:

- what Unbound's per-group logging costs;
- the systemd confinement of an OS component in its own network namespace;
- what HTB's rate limits per device cost in CPU on the alpha's box;
- connection tracking in the bridge table between served ports;
- the nftables redirect of a group's DNS to its Unbound listener, end to end;
- the HAL's DHCP probe on bridged ports; measured in the suite: `udhcpc`'s `ETH_P_IP` socket never saw another router's offers on a bridged port, so the probe reads them on `ETH_P_ALL`, and it finds the router within seconds;
- the mechanisms the research tested only on a newer kernel, on trixie's own 6.12 ([`research/debian-hal-mechanisms`](https://github.com/aquamoth/wrenway/blob/research/debian-hal-mechanisms/docs/research/debian-hal-mechanisms.md), [`research/dns-resolver-and-dnsmasq`](https://github.com/aquamoth/wrenway/blob/research/dns-resolver-and-dnsmasq/docs/research/dns-resolver-and-dnsmasq.md)).
