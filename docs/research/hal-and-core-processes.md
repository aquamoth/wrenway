# The HAL and the core as processes on the image

This answers [Research: the HAL and the core as processes on the image](https://github.com/aquamoth/wrenway/issues/77), on the map [Map: the Debian HAL on the first platform](https://github.com/aquamoth/wrenway/issues/65). It recommends how the HAL and the core run under systemd on the alpha's image. It covers their units, the order they start in, how they restart, their privileges and sandboxing, the sockets and the handshake. The choices that are easy to change later are decided here.

## How this was researched

- **Read in the repo:** ADR 0001, ADR 0002, `docs/design/hal.md`, `CONTEXT.md`, and in the code `crates/core/src/main.rs`, `web/mod.rs`, `web/certificate.rs`, `api/caller.rs`, `hal_link.rs` and `crates/hal/src/varlink/transport.rs`. Also the resolutions of [#70](https://github.com/aquamoth/wrenway/issues/70), [#71](https://github.com/aquamoth/wrenway/issues/71), [#73](https://github.com/aquamoth/wrenway/issues/73) and [#75](https://github.com/aquamoth/wrenway/issues/75).
- **Read the exact sources Debian 13 ships,** from sources.debian.org:
  - systemd `257.13-1~deb13u1`: the privilege and polkit checks, the D-Bus methods and policies of networkd and PID 1, networkd's own unit, and the man pages;
  - dnsmasq `2.91-1+deb13u2`, Unbound `1.26.2-0+deb13u1` and nftables `1.1.3-1`: their units, D-Bus policy and control socket.
- **Read the kernel source,** `linux-6.12.y` stable (trixie's kernel line), for each capability check.
- **Read the source of** the `sd-notify` 0.5.0 crate and of mkosi v25.3's build steps.
- **Nothing was run.** A systemd container needs a range of user IDs. This host has no rootless runtime that gives one (no podman, no `newuidmap`), and the rootful Docker daemon was out of bounds. So nothing below is marked [tested]. Facts read in source are cited inline, and anything else is marked [unverified].

## The decisions in short

- **The HAL** runs as root with only `CAP_NET_ADMIN` and `CAP_NET_RAW` in its bounding set, under `ProtectSystem=strict`. It writes only to `/run/wrenway-hal/` and `/run/systemd/network/`.
- **The HAL's socket** is `/run/wrenway/hal.sock`. It is socket-activated, with owner `root:wrenway-hal` and mode `0660`. The HAL is restarted on every exit and on a hang (watchdog), and systemd never gives up on it.
- **The core** runs as a dynamic user, `wrenway-core`, in the static group `wrenway-hal`, with no capabilities at all. Its store and certificate live in `StateDirectory=wrenway` (`/var/lib/wrenway`).
- **Ports 80 and 443** come from two socket units, named `http` and `https`, bound on IPv4 `0.0.0.0`. The core is started at boot, and any failure of the core reboots the appliance.
- **dnsmasq** gets a unit of our own, because Debian's waits for `network-online.target`. **Unbound** keeps Debian's unit, with a drop-in. The HAL starts both once it has written their configuration. They are not tied to the HAL's lifetime.
- **`nftables.service`** loses its `ExecStop=` flush, so the box never opens at shutdown.
- **No polkit** in the image. None of this needs it.

## The units at a glance

| Unit | What it does | Started by | Ordered after | When it fails |
|---|---|---|---|---|
| `nftables.service` (Debian's, with a drop-in) | loads the closed ruleset | `sysinit.target` | early boot, `Before=network-pre.target` | the HAL's first load replaces whatever is there |
| `systemd-networkd.service` (Debian's) | the DHCP client, the bridge, `.network` files from `/run` | `multi-user.target` | `network-pre.target` | its own `Restart=on-failure` |
| `wrenway-hal.socket` | `/run/wrenway/hal.sock` | `sockets.target` | `sysinit.target` | (none) |
| `wrenway-hal.service` | the HAL | the core's first connection | `nftables.service`, `systemd-networkd.service` | restarted after 1 s, backing off to 30 s, forever |
| `wrenway-https.socket`, `wrenway-http.socket` | `0.0.0.0:443`, `0.0.0.0:80` | `sockets.target` | `sysinit.target` | (none) |
| `wrenway-core.service` | the core | `multi-user.target` | its three sockets | the appliance reboots |
| `wrenway-dnsmasq.service` (ours) | DHCPv4 on the bridge | the HAL, through PID 1 | `dbus.socket` | its own `Restart=on-failure` |
| `unbound.service` (Debian's, with a drop-in) | the resolver | the HAL, through PID 1 | `network.target` | its own `Restart=on-failure` |

## Start order and the handshake

1. `systemd-sysctl` applies the image's static sysctls. `nftables.service` loads the closed ruleset from `/etc/nftables.conf`. It is ordered `Before=network-pre.target` ([Debian's unit](https://sources.debian.org/src/nftables/1.1.3-1/debian/nftables.service/)), and networkd is ordered `After=network-pre.target` ([networkd's unit](https://sources.debian.org/src/systemd/257.13-1~deb13u1/units/systemd-networkd.service.in/)). So the closed ruleset is in place before any interface is configured.
2. `sockets.target` brings up `/run/wrenway/hal.sock`, `0.0.0.0:443`, `0.0.0.0:80` and the D-Bus socket. Connections to them queue in the kernel's backlog until a process accepts them.
3. networkd starts. It configures nothing yet, because no `.network` file of ours exists until the HAL writes one.
4. The core starts. It opens the store and the certificate in `/var/lib/wrenway`, takes the two web sockets from systemd, and connects to `/run/wrenway/hal.sock`.
5. That connection starts `wrenway-hal.service`. The HAL takes its listening socket from systemd, finds its ports (PCI, then USB path), sends `READY=1`, and accepts the connection.
6. **The handshake**, as `hal_link::connect` does it today:
   - The core calls the handshake. The HAL answers with its contract version (9), its product and its ports.
   - On a version mismatch the core exits with code 3, and that reboots the appliance (see "The core").
   - Otherwise the core opens the observation stream first, so nothing seen in between is lost, then hands over every area from the running revision.
7. The HAL converges. It writes `.network` files to `/run/systemd/network/` and reloads networkd. It loads its whole ruleset in one atomic `nft -j` load, which replaces the closed one, and applies `tc`. Then it writes the configuration of dnsmasq and Unbound to `/run/wrenway-hal/` and starts them through PID 1.

Two rules for the HAL follow from this:
- **The HAL changes nothing when it starts.** It waits for the core. After a HAL restart the kernel still holds the last converged state (ruleset, bridge, routes, qdiscs), and the core's re-apply converges from there. A HAL that reset anything at start would cut the household off on every restart.
- **The handshake's time limit must cover the HAL's start.** The core's first call waits in the socket's backlog while systemd starts the HAL. `client.rs` has no time limit on calls today, so this is a note for when hal.md's per-call limit is built.

## The HAL

### What it does, and what each part needs

| What the HAL does | What it needs | Source |
|---|---|---|
| `nft -j` (nfnetlink batches) | `CAP_NET_ADMIN` | [nfnetlink.c L661](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/netfilter/nfnetlink.c?h=linux-6.12.y#n661) |
| `tc -batch`; links, the bridge, routes, rules and managed neighbour entries over rtnetlink | `CAP_NET_ADMIN` for any change (reads need nothing) | [rtnetlink.c L6691](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/core/rtnetlink.c?h=linux-6.12.y#n6691) |
| the DHCP probe on a raw `AF_PACKET` socket per bridged port | `CAP_NET_RAW` | [af_packet.c L3459](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/packet/af_packet.c?h=linux-6.12.y#n3459) |
| `SO_BINDTODEVICE` for the internet check | nothing for a first bind; `CAP_NET_RAW` to change an existing binding | [sock.c L636](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/core/sock.c?h=linux-6.12.y#n636) |
| `SO_MARK`, should it ever be used | `CAP_NET_RAW` or `CAP_NET_ADMIN` | [sock.c L1518](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/core/sock.c?h=linux-6.12.y#n1518) |
| one `CLOCK_REALTIME` timerfd with cancel-on-set | nothing (only the `*_ALARM` clocks need `CAP_WAKE_ALARM`) | `timerfd_create(2)` |
| `networkctl reload` and link calls to networkd over D-Bus | being uid 0 (see below) | [bus-convenience.c L674–741](https://sources.debian.org/src/systemd/257.13-1~deb13u1/src/libsystemd/sd-bus/bus-convenience.c/#L674) |
| starting and restarting dnsmasq and Unbound through PID 1 | being uid 0 (see below) | same |
| writing `/run/systemd/network/*.network` | being uid 0, the owner of that `root:root 0755` directory; no `CAP_DAC_OVERRIDE` | |
| `unbound-control` on `/run/unbound.ctl` | being uid 0, the socket's owner | [remote.c L297–300](https://sources.debian.org/src/unbound/1.26.2-0+deb13u1/daemon/remote.c/#L297), [unbound.c L712](https://sources.debian.org/src/unbound/1.26.2-0+deb13u1/daemon/unbound.c/#L712) |
| dnsmasq's lease signals, and its methods if ever needed | root may send to it; anyone may receive its signals | [Debian's dbus.conf](https://sources.debian.org/src/dnsmasq/2.91-1+deb13u2/debian/dbus.conf/) |
| sysctls (`ip_forward`, `rp_filter`, `gc_thresh1`, IPv6 off) | none at run time: the image ships them | |

Notes on the table:

- **No sysctl is written at run time.** Every value #71 names is fixed, so the image ships them in `/usr/lib/sysctl.d/90-wrenway.conf`. That file has to override `rp_filter = 2` from the defaults ([50-default.conf](https://sources.debian.org/src/systemd/257.13-1~deb13u1/sysctl.d/50-default.conf/)). An interface that appears later, such as a replugged USB NIC, gets the per-interface values from systemd's own udev rule ([99-systemd.rules.in L73](https://sources.debian.org/src/systemd/257.13-1~deb13u1/rules.d/99-systemd.rules.in/#L73)). This lets the HAL run with `ProtectKernelTunables=yes`.
  - If the HAL ever has to write one, `CAP_NET_ADMIN` already gives owner rights on `/proc/sys/net` ([sysctl_net.c L48](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/sysctl_net.c?h=linux-6.12.y#n48)). Only `ProtectKernelTunables=` would have to go.
  - Turning `ip_forward` on at boot is safe. The closed ruleset drops everything forwarded. And until the HAL writes a `.network` file, no port has an address or is even up.
- **Unbound's control socket** is created by Unbound as root, before it drops privileges, with mode `0660` and Unbound's group. So its owner is root, and the HAL connects as the owner. Debian points it at `/run/unbound.ctl` ([remote-control.conf](https://sources.debian.org/src/unbound/1.26.2-0+deb13u1/debian/unbound.conf.d/remote-control.conf/)). A local socket uses no TLS, so no key needs to sit in a read-only `/etc` ([unbound.conf(5), `control-use-cert`](https://sources.debian.org/src/unbound/1.26.2-0+deb13u1/doc/unbound.conf.5.in/#L4082)).
- **No `CAP_NET_BIND_SERVICE`:** the HAL binds no port, and the probe uses `AF_PACKET`. **No `CAP_SYS_ADMIN`:** the alpha has no network namespaces and no sysexts. That one arrives with the plugin installer.

### Root with a bounding set, not a user of its own

**Decision:** the HAL runs as uid 0, with `CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW`.

**Why:** both D-Bus services the HAL calls let a root caller through without asking polkit.

- Every check goes through `bus_verify_polkit_async_full`. Before it asks polkit, it calls `sd_bus_query_sender_privilege(call, -1)` ([bus-polkit.c L559–566](https://sources.debian.org/src/systemd/257.13-1~deb13u1/src/shared/bus-polkit.c/#L559)). With no capability given, that grants access when the sender has the service's own uid, or when the sender is root and the service isn't ([bus-convenience.c L730–736](https://sources.debian.org/src/systemd/257.13-1~deb13u1/src/libsystemd/sd-bus/bus-convenience.c/#L730)).
  - networkd runs as `systemd-network`, and its `Reload` checks `org.freedesktop.network1.reload` this way ([networkd-manager-bus.c L207](https://sources.debian.org/src/systemd/257.13-1~deb13u1/src/network/networkd-manager-bus.c/#L207)). A root HAL passes ("sender is root, we are not root").
  - PID 1 runs as root, and Start/Restart/Stop check `org.freedesktop.systemd1.manage-units` this way ([dbus-util.c L186](https://sources.debian.org/src/systemd/257.13-1~deb13u1/src/core/dbus-util.c/#L186)). A root HAL passes (same uid). The bus policy also lets root send anything to PID 1 ([org.freedesktop.systemd1.conf L18–23](https://sources.debian.org/src/systemd/257.13-1~deb13u1/src/core/org.freedesktop.systemd1.conf/#L18)).
- **A non-root caller is refused when polkitd is absent:** "Treat no PK available as access denied" ([bus-polkit.c L136](https://sources.debian.org/src/systemd/257.13-1~deb13u1/src/shared/bus-polkit.c/#L136)).
- **So a HAL with a user of its own would need:**
  - polkitd in the image (another privileged daemon, with a JavaScript engine for its rules), and a rules file for both actions;
  - `/run/systemd/network` handed to its user through tmpfiles;
  - membership of the `unbound` group.

  That is more parts for the alpha, for no gain in what the HAL can reach.

**The honest trade-off:**
- uid 0 on the system bus can ask PID 1 to start any unit, including a transient one with full root.
- So the bounding set and the sandbox guard against the HAL's bugs, such as a stray write. They do not guard against a HAL that has been taken over.
- ADR 0002 already treats the HAL as the one privileged process to audit, so this changes nothing there.
- Revisit it when the plugin installer arrives. It needs more privilege anyway (namespaces, sysext), and a polkit rule limited to named units would then be worth comparing.

**Children keep the set.** The `nft`, `tc` and `unbound-control` that the HAL starts run as root. With `NoNewPrivileges=yes` they get no more than the HAL's own permitted set, which is exactly the bounding set. That is enough for them. networkd itself runs with `NoNewPrivileges=yes` and a bounding set.

### `wrenway-hal.socket`

```ini
[Unit]
Description=Wrenway HAL socket

[Socket]
ListenStream=/run/wrenway/hal.sock
SocketUser=root
SocketGroup=wrenway-hal
SocketMode=0660
DirectoryMode=0755

[Install]
WantedBy=sockets.target
```

- **The path** follows the development default, `$XDG_RUNTIME_DIR/wrenway/hal.sock` (`Endpoint::development_default`).
- **Who may connect:** root, and the group `wrenway-hal`, whose only member is the core (`SupplementaryGroups=`). `SocketUser=`/`SocketGroup=`/`SocketMode=` are in [systemd.socket(5)](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.socket.xml/#L374). A group is used rather than `SocketUser=wrenway-core`, because the core's user is dynamic. A root shell in the debug profile can still reach it with `varlinkctl`, which is handy in the lab.
- **Why socket activation:**
  - The socket exists with the right owner and mode before either process runs, so there is no window where the HAL created it with other permissions.
  - systemd keeps the socket while the HAL restarts. The core's reconnect then lands at once and simply waits for the new HAL.
  - Start order between the two stops mattering.
- **The trigger limit:** a socket that triggers its service more than 20 times in 2 s fails for good ([systemd.socket(5), TriggerLimitBurst](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.socket.xml/#L868)). The core retries every 500 ms, so it stays far below that.

### `wrenway-hal.service`

```ini
[Unit]
Description=Wrenway HAL (Debian)
After=nftables.service systemd-networkd.service
Wants=systemd-networkd.service
# Never give up: a HAL that is down leaves the box routing as it was last converged.
StartLimitIntervalSec=0

[Service]
Type=notify
ExecStart=/usr/libexec/wrenway/wrenway-hal
# Restarted on any exit, and on a hang through the watchdog.
Restart=always
RestartSec=1s
RestartSteps=5
RestartMaxDelaySec=30s
WatchdogSec=30s

# Privileges: root, with only these two.
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_RAW
NoNewPrivileges=yes

# Writes only here: its own runtime directory, kept across its restarts, and networkd's.
RuntimeDirectory=wrenway-hal
RuntimeDirectoryPreserve=yes
ReadWritePaths=/run/systemd/network

ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
ProtectHostname=yes
ProtectProc=invisible
RestrictAddressFamilies=AF_UNIX AF_NETLINK AF_INET AF_INET6 AF_PACKET
RestrictNamespaces=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM
```

- **No `[Install]` section:** the socket starts the HAL.
- **Ordering:**
  - The HAL is `After=nftables.service`. Debian's unit has `DefaultDependencies=no`, so `sysinit.target` is not ordered after it. Without this line, the closed ruleset's `flush ruleset` could in principle land after the HAL's first load and close the box again.
  - The HAL does not `Require=` it. A broken closed ruleset should not keep the HAL from loading the real one, and a restart of nftables must not restart the HAL.
  - `After=systemd-networkd.service` makes the first `Reload` reach a running networkd. networkd is `Type=notify-reload`, so it counts as started once it is on the bus.
  - The HAL never waits for `network-online.target`. The WAN may be absent.
- **Sandboxing:**
  - networkd's own unit is the template, because it does the same kind of work as a sandboxed, non-root sibling ([systemd-networkd.service.in](https://sources.debian.org/src/systemd/257.13-1~deb13u1/units/systemd-networkd.service.in/)).
  - `ProtectSystem=strict` makes all of `/run` read-only too ([systemd.exec(5) L1421](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.exec.xml/#L1421)). That is why `/run/systemd/network` is listed in `ReadWritePaths=`. The directory must already exist; see "Image pieces" below.
  - Connecting to a Unix socket on a read-only mount still works. Only regular files, directories and symlinks get `EROFS` ([namei.c L497](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/namei.c?h=linux-6.12.y#n497)). That covers the D-Bus socket and `/run/unbound.ctl`.
  - `ProtectKernelModules=yes` still allows automatic module loading as a side effect of netlink requests ([systemd.exec(5) L2132](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.exec.xml/#L2132)). networkd relies on the same thing when it creates bridges.
  - Never `PrivateNetwork=` or `PrivateUsers=`. The HAL's capabilities must apply in the box's own namespaces.
- **Restart:**
  - Every exit, crash or watchdog timeout restarts the HAL after 1 s, backing off to 30 s, forever.
  - `WatchdogSec=` is what makes hal.md's "a HAL that … hangs is restarted by systemd" true. The HAL sends `WATCHDOG=1` about every 10 s from its runtime, using the `sd-notify` crate the core uses too (below). `Type=notify` makes `NotifyAccess=main` implicit ([systemd.service(5)](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.service.xml/#L1128)).
  - Never giving up is the better failure for a household. A HAL that keeps crashing leaves the kernel routing exactly as it was last converged. A reboot would boot closed and stay closed while the HAL still crashes. The cost: schedules and pauses don't take effect while the HAL is down, because its timers are gone.

### What changes in the HAL's code

- **`crates/hal/src/varlink/transport.rs`** needs a `Listener` built from a listening socket systemd handed over: `std::os::unix::net::UnixListener::from(OwnedFd)`, made non-blocking, then `tokio::net::UnixListener::from_std`.
  - Such a listener must not remove its socket file when dropped. Today's `Drop` removes it, and the file belongs to systemd.
  - `HalServer` gains a constructor that takes a `Listener` next to `bind`.
- **The Debian HAL program** takes its socket with `sd_notify::listen_fds()`. It sends `READY=1` once it holds the socket and knows its ports, then `WATCHDOG=1` on a timer.

## The core

### Its user, and the store and certificate on `/var`

**Decision:** `DynamicUser=yes` with `User=wrenway-core`, `StateDirectory=wrenway` and `SupplementaryGroups=wrenway-hal`.

- **No passwd entry is needed.** `/etc` is read-only (#73), and only the group `wrenway-hal` has to be static.
- **DynamicUser brings the sandbox with it.** It implies `ProtectSystem=strict`, `ProtectHome=read-only`, `PrivateTmp`, `RemoveIPC`, `NoNewPrivileges` and `RestrictSUIDSGID` ([systemd.exec(5) L667–717](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.exec.xml/#L667)).
- **The store and the certificate survive** restarts and reboots. `StateDirectory=` is never removed when the unit stops ([L1541–1546](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.exec.xml/#L1541)).
  - It lives in `/var/lib/private/wrenway`, which is `0700` and closed to everyone else, and is reached through `/var/lib/wrenway` ([L1563](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.exec.xml/#L1563)).
  - On v257, with id-mapped mounts, the files belong to "nobody" on the host and to the service's uid inside the unit ([L1488](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.exec.xml/#L1488)). So a uid that changes between boots or images (map 4) doesn't matter.
  - Only a factory reset, or the alpha's reinstall that wipes `/var` (#73), loses them. Resetting in the lab is `rm /var/lib/wrenway/store.sqlite` from the debug profile's root shell; the certificate stays.
- **The core keeps writing the certificate next to the store,** as `Certificate::load_or_create(store_dir)` does today. `--db %S/wrenway/store.sqlite` puts both in the state directory.
- **A fixed system user would work as well.** It needs a static uid that never collides across future images, which DynamicUser makes unnecessary. Both choices are a few unit lines to switch.

### Ports 80 and 443

```ini
# wrenway-https.socket
[Unit]
Description=Wrenway web UI and REST API (HTTPS)

[Socket]
ListenStream=0.0.0.0:443
FileDescriptorName=https
Service=wrenway-core.service

[Install]
WantedBy=sockets.target
```

```ini
# wrenway-http.socket: the doorway
[Unit]
Description=Wrenway doorway (HTTP)

[Socket]
ListenStream=0.0.0.0:80
FileDescriptorName=http
Service=wrenway-core.service

[Install]
WantedBy=sockets.target
```

- **Two socket units, each with a name.** `FileDescriptorName=` names every descriptor of its unit ([systemd.socket(5) L853](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.socket.xml/#L853)). When several socket units feed one service, the order of the descriptors is undefined ([sd_listen_fds(3)](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/sd_listen_fds.xml/)). So the core finds them by name (`LISTEN_FDNAMES`), not by position.
- **`0.0.0.0:port`, IPv4 only.**
  - A bare port would bind IPv6 and accept IPv4 through it ([systemd.socket(5) L199](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.socket.xml/#L199)). Callers would then arrive as `::ffff:a.b.c.d`. `api::caller::resolve` passes `a.ip()` straight to `engine.device_at`, which would then match no lease, so no device would be told apart.
  - Contract v9 is IPv4 only, so IPv4 it is. Adding `.to_canonical()` in `caller.rs` is a cheap guard as well.
  - Binding the wildcard is also what lets nftables redirect a captive group's plain HTTP to the doorway.
- **The WAN can't reach these ports.** The HAL's standing rule closes the WAN side, and the closed ruleset drops everything arriving until the HAL has converged.

### `wrenway-core.service`

```ini
[Unit]
Description=Wrenway core
Wants=wrenway-hal.socket
After=wrenway-hal.socket
# hal.md: the core crashing is fatal, and the appliance restarts.
FailureAction=reboot

[Service]
Type=exec
ExecStart=/usr/libexec/wrenway/wrenway-core \
    --db %S/wrenway/store.sqlite \
    --hal unix:/run/wrenway/hal.sock \
    --ui /usr/share/wrenway/web \
    --snmp-port 161
Sockets=wrenway-https.socket wrenway-http.socket
Restart=no

DynamicUser=yes
User=wrenway-core
SupplementaryGroups=wrenway-hal
StateDirectory=wrenway
StateDirectoryMode=0700

CapabilityBoundingSet=
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
ProtectHostname=yes
ProtectProc=invisible
ProcSubset=pid
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6
RestrictNamespaces=yes
RestrictRealtime=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM

[Install]
WantedBy=multi-user.target
```

- **Started at boot,** not on the first web request. It must hand the HAL its intent whether or not a browser ever comes.
- **`Sockets=` hands it both web sockets** even when it is started directly. It also adds `Wants=` and `After=` on them ([systemd.service(5) L92–97](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.service.xml/#L92)). `%S` is `/var/lib` for a system unit.
- **`Type=exec`:** nothing is ordered after the core, so it needs no readiness signal.
- **No capabilities:** the core binds nothing itself. The SNMP scan only *sends to* port 161 from an ephemeral port, which needs no privilege.
- **Never `PrivateUsers=`.** It would map the group `wrenway-hal` to nobody inside the unit, and the core would lose its way into the HAL's socket.
- **Failure means a reboot,** through `FailureAction=reboot`, a clean `systemctl reboot` ([systemd.unit(5) L1081](https://sources.debian.org/src/systemd/257.13-1~deb13u1/man/systemd.unit.xml/#L1081)).
  - Any non-zero exit or crash counts. That covers exit 1 (store, certificate, a socket), 3 (a refused HAL) and a crash by signal.
  - A `SIGTERM` from systemd ends in exit 0, so a normal stop or shutdown doesn't trigger it.
  - A core that can never start reboots in a loop. That is intended: on map 4, boot counting turns that loop into a fallback to the previous image (ADR 0001). On the alpha, the debug profile's console and the journal on `/var` show why.
  - `soft-reboot` would be faster, but it keeps the kernel's state and doesn't count as a boot for map 4's boot counting, so this uses a full `reboot`.
- **A panic inside one Tokio task doesn't stop the process** in either program; only that task ends. A panic on the main thread exits with code 101, and that does reboot. Making every panic fatal (`panic = "abort"`) is workspace-wide and would let one bad request reboot the router, so it is not recommended for the alpha.

### What changes in the core's code

- **`main.rs` takes the web sockets from systemd** when it has passed them, and binds `--https`/`--http` itself when it hasn't, which keeps development as it is:

  ```rust
  /// The listeners systemd passed (FileDescriptorName= https and http), or None when it passed none.
  fn systemd_listeners() -> anyhow::Result<Option<(TcpListener, TcpListener)>> {
      let mut named = std::collections::HashMap::new();
      for (fd, name) in sd_notify::listen_fds_with_names()? {
          // SAFETY: systemd passed this descriptor to this process, and nothing else here owns it.
          let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
          named.insert(name, TcpListener::from(fd));
      }
      if named.is_empty() {
          return Ok(None);
      }
      let mut take = |name: &str| named.remove(name).ok_or_else(|| anyhow::anyhow!("systemd passed no {name} socket"));
      Ok(Some((take("https")?, take("http")?)))
  }
  ```

  - In plain words: systemd opens the ports and gives the core numbered file handles, starting at 3, plus a list of their names in an environment variable. The one `unsafe` line tells Rust "this number is a socket we own". Rust can't check that itself; systemd's protocol guarantees it.
- **Use the `sd-notify` crate (0.5.0)** rather than `listenfd` or a hand-rolled copy:
  - `listen_fds_with_names()` checks `LISTEN_PID`, reads `LISTEN_FDNAMES` and sets close-on-exec on every descriptor. That last part keeps them out of the children the HAL starts.
  - It is a safe function, and it depends only on `libc`, which is already in `Cargo.lock`.
  - The same crate gives the HAL `READY=1` and the watchdog.
  - `listenfd` only hands out descriptors by position.
- **Everything after that stays the same.** `Listeners` and `web::serve` already take `std::net::TcpListener` and make them non-blocking. The doorway reads the HTTPS port from `local_addr()`, which gives 443.
- **`caller.rs`:** optionally `a.ip().to_canonical()`, as above.
- **No new flags.** The image passes `--db`, `--hal`, `--ui` and `--snmp-port 161`, and no `--scan-range` (#70).

## The daemons around them

- **`wrenway-dnsmasq.service`** is a unit of our own, using only the `dnsmasq-base` package.
  - Debian's `dnsmasq.service` has `Requires=` and `After=network-online.target` ([unit](https://sources.debian.org/src/dnsmasq/2.91-1+deb13u2/debian/dnsmasq.service/)). That would hold DHCP for up to the wait-online timeout on a box with no WAN. It also brings resolvconf hooks and `/etc/dnsmasq.conf`.
  - `dnsmasq-base` alone ships the binary, the D-Bus policy and `/var/lib/misc`, and creates the `dnsmasq` user ([dnsmasq-base.install](https://sources.debian.org/src/dnsmasq/2.91-1+deb13u2/debian/dnsmasq-base.install/), [postinst](https://sources.debian.org/src/dnsmasq/2.91-1+deb13u2/debian/dnsmasq-base.postinst/)). Debian builds it with D-Bus support.

  ```ini
  [Unit]
  Description=Wrenway DHCPv4 server (dnsmasq)
  ConditionPathExists=/run/wrenway-hal/dnsmasq.conf

  [Service]
  # Started means on the bus, so the HAL can follow its lease signals at once.
  Type=dbus
  BusName=uk.org.thekelleys.dnsmasq
  ExecStartPre=/usr/sbin/dnsmasq --test --conf-file=/run/wrenway-hal/dnsmasq.conf
  ExecStart=/usr/sbin/dnsmasq --keep-in-foreground --conf-file=/run/wrenway-hal/dnsmasq.conf
  Restart=on-failure
  ```

- **`unbound.service`** stays Debian's ([unit](https://sources.debian.org/src/unbound/1.26.2-0+deb13u1/debian/unbound.service/): `Type=notify`, `Restart=on-failure`), with a drop-in in `/usr/lib/systemd/system/unbound.service.d/wrenway.conf`:

  ```ini
  [Unit]
  ConditionPathExists=/run/wrenway-hal/unbound.conf

  [Service]
  ExecStart=
  ExecStart=/usr/sbin/unbound -d -p -c /run/wrenway-hal/unbound.conf
  ```

  - Debian's postinst enables it, so it is queued at every boot. The condition makes it a clean skip until the HAL has written its configuration.
  - The HAL writes the whole configuration: listeners, the captive view, and `remote-control` on `/run/unbound.ctl`. The captive view needs the LAN address.
- **The HAL starts them** with `StartUnit`/`RestartUnit` on PID 1, after writing their configuration. It restarts dnsmasq only when the LAN subnet changes (#71), and Unbound likewise; forwarders change through `unbound-control forward`.
  - Neither is `PartOf=` or `BindsTo=` the HAL. A HAL restart must not drop DHCP or DNS.
  - `RuntimeDirectoryPreserve=yes` on the HAL keeps their configuration in place, so they can restart on their own while the HAL is down.
- **`nftables.service`** gets a drop-in, `/usr/lib/systemd/system/nftables.service.d/wrenway.conf`:

  ```ini
  [Service]
  ExecStop=
  ```

  - Debian's unit has `Conflicts=shutdown.target` and `ExecStop=/usr/sbin/nft flush ruleset`. At every shutdown, and so at every reboot the core's failure triggers, the ruleset would be flushed while forwarding is on and the ports still hold their addresses.
  - With the line cleared, the last converged ruleset holds until the kernel stops.
  - `ExecReload=` stays. A reload loads the closed ruleset, which can only close the box, and the HAL's drift check converges it back.
- **networkd** stays Debian's unit and is enabled in the image. Nothing of ours pulls in `network-online.target`, so `systemd-networkd-wait-online.service` never delays boot.

## What happens when…

- **…the HAL crashes or hangs:**
  - The kernel keeps routing exactly as last converged, and dnsmasq and Unbound keep running.
  - systemd restarts the HAL after 1 s (a hang is caught by the watchdog and killed first).
  - The core sees its observation stream end, marks the HAL lost (`engine.disconnected`), and reconnects every 500 ms. The connection lands on systemd's socket.
  - The new HAL does the handshake, re-reads dnsmasq's lease file, and gets every area re-applied. It converges from the kernel's current state, so nothing moves.
  - A confirm window keeps running, since its timer is the core's.
  - What is lost while the HAL is down: its timers (the end times of internet-off, the alarm), until the re-apply.
- **…the core crashes:** the appliance reboots cleanly, boots closed, and converges again from the last confirmed revision. Pending revisions are reverted (hal.md, Boot). The household loses connectivity for one boot.
- **…the core exits because it can't start, or refuses the HAL:** it reboots too, in a loop if the cause persists (see above).
- **…dnsmasq or Unbound crash:** their own `Restart=on-failure`. The HAL sees dnsmasq leave and return on the bus.
- **…the appliance shuts down:** the core, then the HAL, then the daemons stop. The ruleset stays as last converged until power-off.

## Image pieces this needs

- `/usr/lib/sysusers.d/wrenway.conf`: `g wrenway-hal -`. mkosi runs `systemd-sysusers --root` at build ([mkosi v25.3, run_sysusers](https://github.com/systemd/mkosi/blob/v25.3/mkosi/__init__.py#L2879)), so the group lands in the read-only `/etc/group`.
- `/usr/lib/tmpfiles.d/wrenway.conf`: `d /run/systemd/network 0755 root root -`. systemd's own tmpfiles create `/run/systemd/netif` but not `/run/systemd/network` ([systemd-network.conf](https://sources.debian.org/src/systemd/257.13-1~deb13u1/tmpfiles.d/systemd-network.conf/)), and the HAL's `ReadWritePaths=` needs it to exist.
- `/usr/lib/sysctl.d/90-wrenway.conf`: the fixed sysctls above.
- `/etc/nftables.conf`: the closed ruleset (#73).
- A preset enabling `wrenway-hal.socket`, `wrenway-https.socket`, `wrenway-http.socket`, `wrenway-core.service` and `systemd-networkd.service`. mkosi runs `systemctl preset-all` at build ([run_preset](https://github.com/systemd/mkosi/blob/v25.3/mkosi/__init__.py#L2935)).
- The binaries in `/usr/libexec/wrenway/`, and the web UI in `/usr/share/wrenway/web`. These names are placeholders for the PRD.
- **Packages, added to #73's list:**
  - `dbus`, Debian's default system bus, which systemd only recommends ([systemd's control](https://sources.debian.org/src/systemd/257.13-1~deb13u1/debian/control/)). networkctl, PID 1's API and dnsmasq's lease signals all need it.
  - `dnsmasq-base` instead of `dnsmasq`.
  - No `polkitd`.
- **hal.md follow-ups:**
  - "How it runs": "`CAP_NET_ADMIN` and the right to manage systemd units" becomes "root, with only `CAP_NET_ADMIN` and `CAP_NET_RAW`".
  - "Boot", step 2: "systemd starts the core, and the core's first connection starts the HAL".

## Questions for the owner

None. Every choice here is a unit file, a few lines of code or an image file, and none changes what the appliance does for a household beyond what hal.md and ADR 0002 already settle.

## Still unverified

- **Nothing was run** (see "How this was researched"). Each of these should be confirmed once in the hands-on lab, from the debug profile:
  - A root HAL with the bounding set gets through `networkctl reload` and `systemctl restart` with no polkitd. This is read from source, not run.
  - The core, with `DynamicUser=` and `SupplementaryGroups=wrenway-hal`, can connect to a `root:wrenway-hal 0660` socket. [unverified]
  - The id-mapped `StateDirectory=` behaves on the image's `/var` filesystem, and SQLite's WAL files are fine in it. [unverified]
- **`SystemCallFilter=@system-service` and `MemoryDenyWriteExecute=yes`** are enough for the HAL's children (`nft`, `tc`, `unbound-control`), and for the core with `ring` and the bundled SQLite. [unverified] If one gets `EPERM`, the journal says which call, and the line can be loosened.
- **Automatic loading of the modules the HAL needs** under `ProtectKernelModules=yes`: `nft_*`, `sch_htb`, `cls_fw`, `bridge`, and `ifb` if upload shaping uses it. It is documented, and networkd relies on it, but it wasn't tried. [unverified] The fallback is a `modules-load.d` file in the image.
- **Debian's `unbound-helper`** `ExecStartPre=` steps (chroot setup, trust anchor) still read `/etc/unbound/unbound.conf`, not the HAL's file. Whether that matters with `-c /run/wrenway-hal/unbound.conf` is [unverified]. If it does, Unbound gets a unit of our own like dnsmasq, and Debian's is masked in the image.
- **dnsmasq under `Type=dbus`:**
  - That it claims its bus name only once it is ready to serve [unverified].
  - That `--keep-in-foreground` needs no pid file directory [unverified].
- **How much the `ExecStop=` flush actually exposed at shutdown,** that is, whether networkd keeps addresses when it stops [unverified]. The drop-in is cheap either way.
- **The mkosi version the repo will pin** runs sysusers and presets as v25.3 does. [unverified]
