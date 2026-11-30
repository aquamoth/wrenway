# The behaviour suite in containers

Findings and a recommended design for [Research: the behaviour suite in containers](https://github.com/aquamoth/wrenway/issues/76), on the map [Map: the Debian HAL on the first platform](https://github.com/aquamoth/wrenway/issues/65). The choices that are easy to change later are decided here. The PRD ([#79](https://github.com/aquamoth/wrenway/issues/79)) takes them up or overrides them.

## How this was researched

- **Read first:** `docs/design/testing.md`, `docs/design/hal.md`, `docs/development.md`, `CONTEXT.md`, the contract in `crates/hal` (v8), and the decisions in #70 (contract v9), #71 (packages), #72 (no VM lab), #73 (image), #74 and #75. Also the research branches `research/debian-hal-mechanisms` and `research/dns-resolver-and-dnsmasq`.
- **Host:** a developer's Linux computer with kernel 7.0, systemd 255, cgroup v2 with `cpu memory pids` delegated to the user, subuid and subgid ranges, AppArmor on. **Not Debian 13, whose kernel is 6.12.** Everything marked [tested] ran on the 7.0 kernel.
- **What the host had:** rootful Docker (the `docker` group), `unshare`, `systemd-nspawn`, `rootlesskit`. It had **no podman and no `newuidmap`**, and no root.
- **Two kinds of test:**
  - **[tested, rootless]:** plain `unshare --user --map-root-user --net --mount` on the host. One ID mapped, no root.
  - **[tested, rootless podman, nested]:** trixie's own podman 5.4.2, run rootless as an unprivileged user (subuid `100000:65536`) inside a privileged Docker container that ran systemd. The inner container was `debian:trixie` with systemd as PID 1: systemd 257.13, dnsmasq 2.91-1+deb13u2, Unbound 1.26.2, nftables 1.1.3, iproute2 6.15.0, dbus 1.16.2. The user namespace, cgroup delegation and capabilities are the same mechanisms as rootless podman on a bare host. AppArmor and some mount details may differ, because of the nesting.
- **Cleanup:** every container, image and build-cache entry made for this was removed. One side effect stays until the host reboots: loading a bridge-family `ct` rule autoloaded the `nf_conntrack_bridge` module on the host.
- **[unverified]** marks what was not confirmed. No Python was used.

## The design in one view

- **Runtime:** rootless **podman**, one `debian:trixie` container per test, with systemd as PID 1.
- **Inside the container:** the HAL runs as a systemd service, with the shipped profile's packages. The container's own network namespace is the box. Each port is a veth into a namespace: the ISP, a switch with clients, a foreign router.
- **The suite:** a Rust test crate, `crates/behaviour`, run on the host. It plays the core with `wrenway_hal::varlink::VarlinkHal`, the same client the core uses, over the HAL's socket in a bind-mounted directory. It drives traffic with `podman exec … nsenter --net=…` and standard tools.
- **The checks:** one test file per area of contract v9, each asserting real traffic. A file is added only when the HAL gets that area.
- **`cargo xtask test behaviour`:** a new suite after `rust`, on Linux only. Its log is `test-results/behaviour.log`, and what each failing test leaves behind goes in `test-results/behaviour/<test>/`.

## 1. The container runtime: rootless podman

### The candidates

| Runtime | Rootless? | systemd as PID 1 | Verdict |
|---|---|---|---|
| **podman** | Yes. It needs `newuidmap`/`newgidmap` and a subuid range ([rootless tutorial](https://github.com/containers/podman/blob/main/docs/tutorials/rootless_tutorial.md)). No daemon. | Native. `--systemd=always` mounts tmpfs on `/run`, `/run/lock`, `/tmp` and `/var/lib/journal`, sets the stop signal to SIGRTMIN+3, and "on cgroup v2, /sys/fs/cgroup is mounted writable" ([podman-run](https://docs.podman.io/en/stable/markdown/podman-run.1.html)). | **Recommended.** It is packaged in Debian, Ubuntu and Fedora, and trixie has 5.4.2. |
| **Docker, rootless** | Yes. It needs the same `uidmap` tools, plus a per-user daemon set up with `dockerd-rootless-setuptool.sh` ([docs](https://docs.docker.com/engine/security/rootless/)). It must not run beside the system daemon without `--force`. | Not native. On this host, rootful Docker without `--privileged` mounted `/sys/fs/cgroup` read-only, and systemd exited: "Failed to create /init.scope control group: Read-only file system" [tested, rootful Docker]. | A second daemon per developer, and a shim for systemd. |
| **Docker, the `docker` group** | No. The group is root-equivalent. | As above. | Not rootless. |
| **systemd-nspawn** | Only with `systemd-nsresourced` and `systemd-mountfsd` on the host. Unprivileged runs take disk images, or directories "owned by the 'foreign' UID range" ([man page](https://www.freedesktop.org/software/systemd/man/latest/systemd-nspawn.html)). Those services came with systemd 256 ([LWN](https://lwn.net/Articles/972737)). | Native. | Not on hosts with systemd 255, such as this one or Ubuntu 24.04, and its directory rules are newer still [unverified which version]. Not now. |
| **Plain `unshare`** | Yes, but without `newuidmap` it maps **one** ID. | Daemons that drop to their own user fail. Unmapped IDs can't be set: `tcpdump` died with "Couldn't change to 'tcpdump' uid=112 gid=115: Operation not permitted" [tested, rootless]. The same applies to `systemd-network`, `dnsmasq` and `unbound`. | With `newuidmap` it works, but then we would be writing podman: image pull, storage, cgroups and cleanup. |

### What a developer installs, once, with root

- `podman` and `uidmap` (Debian and Ubuntu package names), and a subuid and subgid range for the user (`usermod --add-subuids` and `--add-subgids`, or the distribution's default for new users).
- Nothing else. The suite runs unprivileged from then on.

### How the container runs [tested, rootless podman, nested]

```sh
podman run -d --name wrenway-b-<id> --label wrenway.behaviour=1 \
  --network none \
  --cap-add NET_ADMIN,NET_RAW,SYS_ADMIN \
  --security-opt unmask=/proc/sys \
  --systemd=always \
  -v $XDG_RUNTIME_DIR/wrenway-behaviour/<id>:/run/wrenway \
  wrenway-behaviour:<hash> /sbin/init
```

- **`--network none`:** the container gets a network namespace of its own with only `lo`. The suite builds everything else inside it, so there is no real network, and tests and checkouts never clash.
- **`NET_ADMIN, NET_RAW`:** the HAL's own powers (nftables, tc, links, raw sockets).
- **`SYS_ADMIN`:** only for the testbed's nested namespaces. Without it, `ip netns add` failed: "mount --make-shared /run/netns failed: Operation not permitted" [tested]. Every capability is held in the container's user namespace only, so none of them reaches the host.
- **`unmask=/proc/sys`:** podman mounts `/proc/sys` read-only by default ([podman-run](https://docs.podman.io/en/stable/markdown/podman-run.1.html)). The HAL sets per-namespace sysctls such as `ip_forward` and `rp_filter`. With the unmask, network sysctls could be written and others still could not: `kernel.hostname` gave "permission denied" [tested].
- **Boot time:** systemd reached `running` in about 0.7 s, and 8 containers booted in parallel in 1.8 s. Removing 8 took 0.8 s. An idle container used about 6 MB [tested, rootless podman, nested].
- **Inside, the map was** `0 1000 1` and `1 100000 65536`, so every Debian system user exists [tested].

## 2. Inside the container: systemd and the HAL's packages

- **The image recipe** is a `Containerfile` in the repository. It starts `FROM docker.io/library/debian:trixie@sha256:<digest>`, pinned by digest, and installs:
  - the **shipped profile's package list**, read from the same file the mkosi configuration uses, with `--no-install-recommends` as mkosi installs;
  - **the testbed's tools**, which never go in the image: `iperf3`, `tcpdump`, `bind9-dnsutils`, `curl`, `busybox`, `socat`, `iputils-ping`, `arping`.

  It is tagged `wrenway-behaviour:<hash of the Containerfile and the package list>` and rebuilt only when that hash changes. The first run needs the internet.
- **Exact versions:** the container installs from trixie and trixie-security when it is built, and the suite writes `dpkg-query -W` into its log. Pinning both the image and the container to one `snapshot.debian.org` date waits until a version mismatch first causes trouble.
- **What runs, as found [tested, rootless podman, nested]:**
  - **systemd-networkd** started, ran its DHCP client on the WAN veth with `RouteTable=101`, and set up a bridge with `ConfigureWithoutCarrier=yes`. `networkctl reload`, `networkctl status --json=short` and the D-Bus `Link.Describe` call all worked. Without root it warned and carried on: "Failed to increase receive buffer size … ignoring", and "Unable to load sysctl monitor BPF program, ignoring". It needed no udev.
  - **dnsmasq** ran DHCPv4 only (`--port=0 --enable-dbus`) as a unit on the bridge. On the system bus it sent `DhcpLeaseAdded` with `"192.168.77.184"`, `"02:00:00:00:00:01"` and `"tablet"`.
  - **Unbound** served two listeners, one normal and one with `interface-view` for captive groups. It ran as a unit with a configuration in `/run`.
  - **dbus** ran as the system bus.
  - **systemd-timesyncd does not run in a container.** Its unit has `ConditionCapability=CAP_SYS_TIME` and `ConditionVirtualization=!container`, and its condition result was `no` [tested].
- **The HAL** is the trixie build of the Debian HAL's binary, bind-mounted read-only, and started with the image's unit file once [Research: the HAL and the core as processes](https://github.com/aquamoth/wrenway/issues/77) settles it. Until then it is started with `systemd-run` with the same capabilities.
- **Building the HAL for trixie:** with `cargo build` inside a `docker.io/library/rust:<pinned>` container, whose current images are trixie with glibc 2.41 [tested: `rust:latest` reported `VERSION_CODENAME=trixie` and glibc 2.41]. The output goes to `target/trixie/`, with the cargo registry cached. This matches #73, where the image's binaries are built in a trixie environment, and it avoids a host glibc newer than trixie's.

## 3. The testbed: ports, the ISP and clients

All of it lives inside the one container. The suite names the pieces once, in Rust (`Testbed`), so a test never writes `ip` commands.

- **The box:** the container's own network namespace, where the HAL runs.
- **Ports:** veths named `wp1`, `wp2` and `wp3` in the box's namespace. The handshake's `ports` is `[1, 2, 3]`.
- **The ISP:** a namespace on port 1 by default, which `Testbed::move_isp(port)` moves. It has:
  - a DHCP server (dnsmasq with a 2-minute lease, a router and a DNS server);
  - a fake internet: `203.0.113.10` on its loopback with an `iperf3` server, HTTPS on port 443, and a DNS server that answers the internet check's host and some `example.com` names.

  `cut()` takes its link down, and `stop_https()` makes the internet check fail while DHCP still answers.
- **A switch:** a namespace with a plain bridge, on port 2, standing in for an unmanaged switch. Clients hang off it.
- **Clients:** one namespace per device, with a fixed MAC address (`02:00:00:00:00:NN`). Each gets its address with `busybox udhcpc` and a ten-line `sh` script baked into the container, which sets the address and route. Busybox ships none: `/usr/share/udhcpc/` doesn't exist in trixie [tested]. A client sits behind the switch, or alone on port 3 when a check needs it on another served port.
- **A foreign router:** a namespace with its own DHCP server, for "another router" checks and the probe.
- **The core's served ports** are stand-ins: a listener on 80 and 443 at the LAN address answers a fixed marker, and the one on 80 says `doorway`. It stands for the core, which systemd starts from sockets on the image (#70).
- **Entering namespaces: `nsenter --net=/run/netns/<name>`, never `ip netns exec` or `ip -n`.** In rootless podman, both of those failed with "mount of /sys failed: Operation not permitted", even with `--privileged`, while `nsenter` worked [tested, nested]. Mounting a fresh sysfs by hand in a new namespace did work, so the cause is in how `ip` remounts `/sys` [unverified]. `ip netns exec` did work under plain `unshare` on the host [tested, rootless].
- **Cost:** one `podman exec … nsenter … ping` took about 135 ms [tested, nested]. Probes run concurrently from the host (tokio), so a reachability matrix of about 40 probes with a 1-second deadline takes about 1.5 s. A helper inside the container, which would run many probes in one exec, comes only if that ever gets slow.

### What the host kernel ran, rootless [tested]

Both under `unshare` with one ID on the host, and in rootless podman:

- bridges, veths, nested namespaces, IPv4 forwarding and masquerade;
- one `nft -f` transaction with an inet table (`ether saddr vmap`, `ct mark`, nat, `redirect`), a netdev table with **ingress and egress** hooks, and a **bridge table with `ct state`**;
- the black hole: netdev ingress drop plus egress drop left a client with no answer from the router at all, not even ARP;
- `log group N` to nflog, seen with `tcpdump -i nflog:N`;
- HTB with fq_codel leaves, a `fw` filter, `meta priority` classification and `tc class change`. Against limits of 2000 kbit/s down and 500 kbit/s up, iperf3 measured 1887 and 418 kbit/s. After a change to 4000 it measured 3774;
- managed neighbour entries. Unplugging a client turned its entry FAILED after 36 s, and replugging a silent client made it REACHABLE again after 5 s.
- Unbound's captive listener, reached through an nftables `redirect` keyed on the hardware address (the details are in section 7).

## 4. What doesn't work without root or on the host's kernel

| Thing | Why | Where it is checked instead |
|---|---|---|
| **Setting the clock, clock jumps, timesyncd** | `clock_settime` checks `CAP_SYS_TIME` in the initial user namespace, so `date -s` gave "Operation not permitted" [tested]. Time namespaces offset only the monotonic and boot-time clocks, not `CLOCK_REALTIME` ([time_namespaces(7)](https://man7.org/linux/man-pages/man7/time_namespaces.7.html)). timesyncd's unit won't start in a container (section 2). Rootful podman with `SYS_TIME` would set the **host's** clock, so it is out. | **The suite checks `Now` and the alarm. Jumps are not checked in containers.** The HAL's handling of a jump has a unit test with a fake event source (layer 1). The real `ECANCELED` path, and timesyncd syncing and stepping, are checked by hand in the hands-on lab: the debug profile, `date -s` on the console, then NTP stepping back. Map 4's smoke tests automate it with the fake NTP server that can jump (`testing.md`). |
| **`gc_thresh1`** | The neighbour-table GC thresholds exist only in the initial network namespace. `/proc/sys/net/ipv4/neigh/default/` is absent in a child namespace [tested]. | The HAL must treat a missing `gc_thresh1` as a warning, not a failure. It is set for real on the box, and checked in the hands-on lab. |
| **Host sysctl defaults leak in** | A new network namespace copied the host's `rp_filter=2`, although no file in the container set it [tested]. | Not a gap but a rule for the HAL: **set every sysctl the HAL relies on** (`rp_filter=0`, `ip_forward`, …), never assume the kernel default. |
| **Host AppArmor profiles attach to container binaries** | The host's `usr.sbin.dnsmasq` profile (from its `apparmor-profiles` package) confined the container's `/usr/sbin/dnsmasq` (`dnsmasq (enforce)`). It refused lease files in `/run` and `/tmp` [tested, nested, where the container ran unconfined]. Whether rootless podman on a bare host behaves the same is [unverified]. | The HAL keeps dnsmasq's leases at Debian's path `/var/lib/misc/dnsmasq.leases`, which #71 allows and stock profiles permit. The suite's preflight reads `/proc/<pid>/attr/current` of each daemon after start. If a host profile confines it, the suite fails and names the profile. |
| **Kernel modules** | The bridge-family `ct` rule autoloaded `nf_conntrack_bridge` from a rootless namespace [tested]. A host that blacklists a module would block a rule. | Preflight lists what failed. The real list is checked on the box. |
| **trixie's 6.12 kernel** | The suite runs on the developer's kernel. | In the hands-on lab and on the alpha's box, by hand, as `testing.md` says. |
| **Real NICs, port numbering by PCI and USB path, USB replug, carrier on real hardware** | Veths have no PCI or USB path. | The hands-on lab (virtio-net, the PCI order) and the box (the USB NIC). |
| **Boot ordering of the whole image, the read-only `/usr`, and the HAL's sandboxing as shipped** | The container isn't the image. | The hands-on lab. |
| **CPU cost** | The host isn't the box. | The alpha's box. |

**Which ports the HAL serves in a container:** veths have no PCI or USB path, so the general numbering rule from #72 can't place them. **Decided here:** a hardware model's port table (#70, #72) may name interfaces by name as well as by path, and the suite hands the HAL a table `1 = wp1, 2 = wp2, 3 = wp3`. The table is the model's own mechanism, so nothing test-only goes into the HAL.

## 5. How the suite plays the core over Varlink

- **The socket:** the HAL listens on `/run/wrenway/hal.sock` in the container (the final path is #77's). That directory is a bind mount of `$XDG_RUNTIME_DIR/wrenway-behaviour/<id>/` on the host. The socket file showed up on the host owned by the developer's own UID, and a host process connected and got an answer [tested, nested]. The host path was 29 bytes, well inside the 108-byte limit that `Endpoint` documents.
- **The client:** `VarlinkHal` over `Endpoint::Unix(...)`, from `crates/hal`. It is the core's own end of the contract, so the suite never writes a second client and never imports the core.
- **Each test:**
  1. starts its container and testbed;
  2. connects and checks the handshake;
  3. starts `observe()` into a recorder;
  4. hands every area a whole state with `apply_*`, each with a 10-second limit as the core has;
  5. drives traffic;
  6. asserts traffic and observations with deadlines: `recorder.wait_for(|o| …, Duration)`.
- **The suite never reads the HAL's OS state to pass a check.** `nft -j`, `tc -j`, `ip -j` and the journal are collected only as evidence when a test fails. That keeps the suite valid for any HAL, a third party's included.
- **Restarts:** `Testbed::restart_hal()` restarts the unit and reconnects, as the core does after a HAL dies. Checks then show that the OS state stood throughout, and that re-applying changes nothing.

## 6. The internet check in the suite

- The check host is a constant in the HAL (#70), and the check means "DNS resolves and HTTPS opens with the certificate verified" (#72).
- **Decided here:** the ISP's DNS answers that host with `203.0.113.10`, which serves HTTPS with a certificate from a **test CA**. The suite makes both at start with `rcgen`, already a workspace dependency.
- The test CA goes into **the container's** trust store with `update-ca-certificates`, never the image's.
- That binds the HAL to **verify against the OS trust store** (for example `rustls-platform-verifier` or `rustls-native-certs`), not built-in roots. The image's store then works the same on the box.

## 7. The checks, per area of contract v9

Conventions:
- **"Reached":** a TCP connect, or a DNS answer, within 1 s.
- **"Not reached":** refused or silent.
- **"Silent":** no reply of any kind within 1 s. No RST, no ICMP, no ARP reply.

Addresses are from `192.0.2.0/24`, `198.51.100.0/24` and `203.0.113.0/24`, plus the LAN subnet the test picks.

Each file is written when the HAL gets that area, in the order the HAL is built. The list is the destination, not a first slice.

### Contract and restarts (`contract.rs`)

- The handshake names contract 9 and `ports` `[1, 2, 3]`.
- **Boot closed:** before any area is applied, a client gets no internet and no peer. That holds while the image's static ruleset is the one loaded.
- **Restart:** restart the HAL with established TCP flows open. They survive. Traffic keeps following the last state while the HAL is down. Re-applying the same states after reconnecting breaks no flow.

### Networks (`networks.rs`)

- The appliance answers ping and ARP at the LAN address on a served port. It doesn't answer at that address from the ISP side.
- With a group that has internet, a client reaches `203.0.113.10`, and the ISP's server sees the WAN lease address as the source (NAT).
- **Moving the WAN:** move the ISP to port 3 and apply `wan: 3`. Traffic now leaves through port 3 with that port's lease address. Port 1 routes nothing.
- **A new LAN subnet:** the appliance answers at the new address and not at the old one. A client that renews gets an address in the new subnet. `router.home.arpa` answers the new address.
- **Converge, don't reload:** apply the same state again. An established TCP flow survives, and a client's renewal keeps its address. A name looked up through the resolver is not asked of the ISP's DNS again (the ISP's DNS logs each query).
- **The WAN side is closed:** from the ISP namespace, 80 and 443 at the WAN lease address are not reached.
- **The resolver forwards to the lease's servers:** change the DNS server in the ISP's DHCP options and renew. The next lookup reaches the new server.
- **IPv6 is off:** a client gets no router advertisement. IPv6 link-local ping between clients on ports 2 and 3 fails.
- **mDNS** (once avahi is in the image): `router.local` is answered on the LAN and not from the ISP side.

### Reachability (`reachability.rs`)

- **The matrix:** for groups G1 to Gn, each with a client, every ordered pair (a in Gi, b in Gj) is reached exactly when Gj is in Gi's `reaches`, own group included. Pairs run concurrently.
- **Replies come back:** when a may reach b and b may not reach a, a's connection works and b's new connection doesn't.
- **Between served ports:** the same matrix holds for clients on ports 2 and 3. That is the bridge table, and the bridge's connection tracking carries the replies [tested on 7.0 with a hand-written rule].
- **Internet:** `203.0.113.10:443` is reached exactly when `internet` is true.
- **Management:** the LAN address's 80 and 443 are reached exactly when `management` is true. DNS (UDP and TCP 53) and DHCP are reached whatever it says.
- **Pause:**
  - A paused device reaches nothing: no DNS, no management, no internet, no peer.
  - Its DHCP renewal still succeeds, with the same address.
  - Resumed, it reaches everything again within 1 s.
  - A paused device's own group-mates are unaffected.
- **The black hole:**
  - The device's ARP for the appliance goes unanswered (`arping`).
  - Ping, TCP and DNS are silent. Its DHCP discover gets no offer.
  - A device that may reach every group gets nothing back from it.
  - Every dropped packet is logged. How that is observed waits for the HAL's choice of log (nflog worked in a rootless namespace [tested]).
- **Captive** [tested end to end on 7.0, with hand-written rules and Unbound]:
  - A captive client asking the appliance any name gets the appliance's LAN address with TTL 0.
  - DNS sent to a foreign server (`203.0.113.10`) gets the same answer, through the redirect.
  - `http://` to any address returns `doorway`.
  - `router.home.arpa` answers the LAN address.
  - A non-captive client in another group gets the real answers at the same time.
- **Moving a device:** only its own new connections follow the new group. Other devices' established flows survive.

### Internet off (`internet_off.rs`)

- A group in `groups` doesn't reach the internet. Its management, DNS and peers still follow reachability.
- With `until` 3 s ahead, the internet comes back by itself within 4 s, with no call from the suite.
- With `until` in the past, the internet is on at once.
- When the group is taken out of the state, the internet is back within 1 s.

### Rate limits (`rate_limits.rs`)

- **Each way:** a throttled device's download and upload, each measured with iperf3 for 4 s, land between 75% and 105% of the limit. The measured values were 94% down and 84% up [tested].
- **The limit is per device:** two devices of the same group, measured together, each get close to the full limit.
- A device in no throttled group goes at least 10 times the limit.
- **A changed limit** shows in the next measurement. A device moved out is unthrottled at once.
- A throttled group with no devices applies without error.

### DHCP (`dhcp.rs`)

- A client on a listed port gets a lease in the LAN subnet. The router and the DNS server it names are the LAN address, and the hostname it sent is kept.
- A client on a served port that isn't listed gets no offer. Neither does one on the WAN port.
- Re-applying the same state, or restarting the HAL, keeps a client's address on renewal.
- A DHCPv6 solicit gets no answer.
- Paused and black-holed devices: see reachability.

### Clock (`clock.rs`)

- `Now` is within 1 s of the host's clock, which the container shares. It is UTC, with no zone (v9).
- An alarm 2 s ahead brings exactly one clock reading on the stream, no earlier than `wake_at` and within 1 s after it.
- An alarm in the past brings one reading at once.
- A new alarm replaces the old: the old time passes silently.
- A null alarm brings nothing.
- **Not here:** jumps and NTP (section 4).

### Observations (`observations.rs`)

- **Lease:**
  - After a client's DHCP, a `lease` arrives with its hardware address, its IP address and its hostname.
  - A core that subscribes later hears the current leases first.
  - A HAL restart doesn't lose them: the HAL reads dnsmasq's lease file once at start (#71).
- **Upstream:**
  - The ISP on port 1 brings `upstream {port: 1, lease: {address, gateway, obtained}}`.
  - Once the check host resolves and its HTTPS verifies, `internet` turns true and `reached_internet` is set. When `stop_https()` runs, `internet` turns false and `reached_internet` stays.
  - A renewal keeps `obtained`. The ISP's lease is 2 minutes, so this test is slow.
  - When the ISP is cut, port 1's report has no lease.
  - **The probe:** a foreign router on a served port brings an upstream lease for that port. Nothing is configured from it: the port has no address and no route, and `internet` stays false.
  - A core that reconnects hears the same `obtained` times.
- **Presence:**
  - A client that talks to the box turns `online: true`.
  - After its link goes down, it turns `online: false` within 60 s. The measured part was FAILED after 36 s, before the HAL's grace period [tested].
  - A silent client stays online for more than 60 s, because the managed entry re-probes it.
  - The start of the stream lists every address online now.
  - A device with a fixed address and no lease, such as a switch, is online once it talks to the box.

## 8. How it fits `cargo xtask test`

- **A new suite, `behaviour`,** after `rust` and before `web`, run by `cargo test -p wrenway-behaviour`. The `rust` suite becomes `cargo test --workspace --exclude wrenway-behaviour`, so the unit tests never need podman.
- **On Linux it is part of `cargo xtask test`.** A missing podman, `newuidmap`, subuid range or cgroup delegation is a **failure**, not a skip, and the log says how to fix it. A skip would let a HAL change pass untested. **On Windows** it isn't in the default list, and naming it exits 2, as an unknown suite does today.
- **Preflight**, before any test:
  - `podman info` says rootless and cgroup v2;
  - the image is built or current;
  - the trixie HAL binary is built;
  - stale `wrenway.behaviour=1` containers from a killed run are removed.
- **Exit codes:** the xtask's own: 0 only when every suite passed. `cargo test` exits 101 on a failed test, which makes the suite FAILED.
- **Results:**
  - `test-results/behaviour.log` holds the libtest output and the package versions.
  - `test-results/summary.json` gets the suite's line, as for the others.
  - `test-results/behaviour/<test>/` is written **only for a failing test**. It holds:
    - `hal-calls.jsonl` (each state handed over) and `observations.jsonl`;
    - the container's journal;
    - `nft -j list ruleset`, `tc -j -s qdisc` and `class`, and `ip -j addr`, `route`, `rule` and `neigh` for every namespace;
    - dnsmasq's lease file;
    - a pcap of each port.
  - No JUnit: libtest has it only on nightly, and nothing reads it yet.
- **Isolation:** each test has its own container, network namespace and socket directory. Tests run in parallel under libtest's threads, and several checkouts can run at once.
- **Keeping a container:** `WRENWAY_BEHAVIOUR_KEEP=1` keeps a failed test's container running and prints its name, so an agent can explore it with `podman exec`.
- **Time:** dominated by the slowest test. That is the upstream renewal (more than 60 s), then presence (up to 60 s) and the rate limits (16 s). The rest takes seconds, in parallel. A full run should take about two minutes once the image and the HAL are built [unverified until it exists].

## 9. The measurements in `testing.md`

| Measurement | Where |
|---|---|
| What Unbound's per-group logging costs | Neither: map 4 (out of scope on #65). |
| The systemd confinement of an OS component in its own network namespace | Neither: map 5 (out of scope on #65). |
| Whether QEMU's `igb` reports carrier loss | Already answered by #68 (both do). The lab stays on virtio-net. |
| HTB's CPU cost per device on the alpha's box | **The box.** The suite checks only that the rate holds. |
| Connection tracking in the bridge table between served ports | **The suite**, on the host's kernel: "Between served ports" under reachability. A hand-written rule already worked on 7.0 [tested]. |
| The nftables redirect of a group's DNS to its Unbound listener, end to end | **The suite**: "Captive" under reachability. It already worked end to end on 7.0 with `interface-view` [tested]. |
| The HAL's DHCP probe on bridged ports | **The suite**: "The probe" under upstream. See the finding below. |
| The research's mechanisms on trixie's 6.12 | **The hands-on lab and the box**, by hand. The suite only ever runs on the developer's kernel. |

**The probe needs an `ETH_P_ALL` socket.** On a bridge port, `tcpdump` saw the foreign router's offers arrive on `wp3`. `busybox udhcpc`, whose packet socket is `ETH_P_IP`, never got them and failed with "no lease" [tested].
- That fits the receive path in [`net/core/dev.c`](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/plain/net/core/dev.c?h=v6.12) (`__netif_receive_skb_core`). Catch-all taps run before the bridge's `rx_handler`, and protocol-specific handlers run after it, which a bridged frame never reaches.
- So the HAL's probe (#71) opens `ETH_P_ALL` with a filter for UDP port 68.
- Another test was inconclusive: `udhcpc` also failed with `wp3` taken out of the bridge [unverified why].

## 10. What this binds in the HAL (for the PRD)

Each was found here and is easy to change:

- **Sysctls:** set every one the HAL relies on (`rp_filter=0` and so on). A missing `gc_thresh1` is a warning.
- **dnsmasq's lease file** is `/var/lib/misc/dnsmasq.leases`.
- **Unbound's configuration** must not depend on `/var/lib/unbound/root.key`. With `--no-install-recommends`, `dns-root-data` isn't installed, and Unbound's stock unit failed: "unable to open /var/lib/unbound/root.key" [tested]. Either the HAL writes `module-config: "iterator"` (it only forwards), or the image adds `dns-root-data`. **Decided here:** iterator only, since the alpha's resolver forwards.
- **The internet check** verifies against the OS trust store.
- **The port table** may name interfaces by name.
- **The WAN rule** must leave the connected routes in `main` ahead of the lease's table. A hand-written `lookup 101` placed before `main` sent replies to LAN clients out of the WAN [tested]. `main suppress_prefixlength 0` ahead of it fixed that.
- **Never `ip netns exec` in the HAL**, if it ever enters a namespace (plugins later): use `setns`.

**Contract gaps the suite can't check yet:**
- Nothing in v9 says how a group's dropped traffic is logged (the setup group's), so "logged" can't be asserted until the HAL picks its log.
- v9 doesn't say whether a connection that is already open survives a group's internet going off, so the suite asserts nothing about it.

## Questions for the owner

None. Everything above is easy to change, and decided as such.

## Still unverified

- That rootless podman on a bare host (not nested in Docker) behaves as tested: `ip netns exec` failing, and host AppArmor profiles attaching to container binaries.
- The cause of `ip netns exec` failing in rootless podman.
- Which systemd version first allows an unprivileged `systemd-nspawn --directory=`.
- Why `udhcpc` got no lease on `wp3` outside the bridge.
- Everything marked [tested] on trixie's 6.12 kernel. It ran on 7.0.
- The suite's total time, until it exists.
- Whether exact package versions in the container and the image ever drift apart enough to matter.
