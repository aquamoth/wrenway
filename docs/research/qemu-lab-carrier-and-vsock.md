# Research: QEMU in the lab: carrier loss and the HAL's socket

Research date: 2026-11-30. Ticket: #68, on the map #65. It builds on [Research: a VM lab where agents test the appliance](https://github.com/aquamoth/wrenway/blob/research/vm-lab-for-agents/docs/research/vm-lab-for-agents.md) (#14) and doesn't repeat it.

Markers: **[tested]** means checked on a local x86-64 Linux host: Ubuntu 24.04, kernel 7.0, QEMU 8.2.2, socat 1.8.0. No guest kernel was booted, so tests stop at what the emulated hardware shows a guest. **[unverified]** means no primary source was found. "Inferred" means it follows from cited facts but was not checked directly. Other claims cite a source. Source code was read on QEMU's and Linux's master branches in November 2026.

## Questions

1. Does QEMU's `igb` model report carrier loss to the guest on QMP `set_link off`, or must the lab stay on `virtio-net`? Does either show the guest a stable, NIC-like interface name?
2. How is the HAL's Varlink socket in the guest forwarded to the host over virtio-vsock, when QEMU runs in an unprivileged user and network namespace?

## TL;DR

- **Both `igb` and `virtio-net` report a cable pull to the guest.** `set_link off` makes each model tell the guest's driver, and the driver calls `netif_carrier_off()`. The HAL sees carrier loss either way. The lab doesn't have to stay on virtio-net for this.
- **The difference is link-up timing.** virtio-net reports link up at once. igb restarts autonegotiation and reports link up after 500 ms, more like a real NIC. igb also reports a real speed: its `STATUS` register says 1000 Mb/s **[tested]**.
- **Keep virtio-net as the default.** Use igb on a port when a test wants an Intel driver and a link-up delay. The topology can pick the model per port.
- **Interface names come from the PCI position, not the model.** Both are PCI NICs, so udev names them the same way. Put each NIC behind its own PCIe root port on a `q35` machine, at a fixed address: the guest then sees `enp1s0`, `enp2s0`, the same names a typical two-NIC mini PC shows.
- **vhost-vsock works in the unprivileged lab namespace [tested].** QEMU opens `/dev/vhost-vsock` with the user's `kvm` group, the same way it opens `/dev/kvm`.
- **Give every lab instance private vsock CIDs.** Since Linux 7.0 a network namespace can be in vsock "local" mode. An unprivileged user can set this up, and then every instance can use CID 3 and nothing outside it can reach it [tested]. On older kernels CIDs are host-wide, and the lab tool must pick a free one.
- **Forward with socat, not our own code.** In the guest, a lab-profile socket unit listens on a vsock port and hands each connection to `socat STDIO UNIX-CONNECT:<HAL socket>`. On the host, `socat UNIX-LISTEN:<path>,fork VSOCK-CONNECT:3:<port>` runs inside the lab instance. The suite connects to that Unix socket with the `Endpoint` it already has.

## 1. Carrier loss on `set_link`

### 1.1 What `set_link` does in QEMU

- `set_link` takes a net client name (a NIC's device id, or a backend's id) and up or down ([qemu-qapi-net]).
- `net_client_set_link()` sets `link_down` on the named client and calls its `link_status_changed` hook. When the named client is a backend whose peer is a NIC, it sets the NIC's `link_down` too and calls the NIC's hook ([qemu-net-c]). So naming the NIC's device id is enough.
- QEMU drops frames in both directions while a link is down, whatever the model. `qemu_send_packet_async` returns early when the sender's `link_down` is set, and delivery returns early when the receiver's is set ([qemu-net-c]). So an "unplugged" port carries no traffic even with a model that doesn't tell the guest.

### 1.2 igb

- QEMU side. `igb_set_link_status` calls `igb_core_set_link_status` ([qemu-igb-c]). On link down it clears `STATUS.LU`, and clears link-up and autoneg-complete in the PHY's `BMSR`. When `STATUS` changed, it raises the `LSC` (link status change) interrupt ([qemu-igb-core], [qemu-e1000x-h]).
- On link up, autonegotiation is on and was cleared on link down, so QEMU restarts it. A 500 ms timer then sets link up and raises `LSC` again ([qemu-igb-core] `igb_autoneg_timer`, [qemu-e1000x-c] `e1000x_restart_autoneg`). e1000e has the same code ([qemu-e1000e-core]).
- Guest side. The Linux igb driver handles `E1000_ICR_LSC` by setting `get_link_status` and firing its watchdog at once ([linux-igb-main]). The watchdog calls `igb_has_link()`, which reads the PHY's link bit (`igb_check_for_copper_link` → `igb_phy_has_link`) ([linux-igb-mac]). With no link it logs "NIC Link is Down" and calls `netif_carrier_off()` ([linux-igb-main] `igb_watchdog_task`).
- **[tested]** at the hardware level. A VM with igb and no OS was booted to firmware, which maps the NIC's registers. Reading them through the QEMU monitor:

  | Moment | igb `STATUS` | igb `ICR` |
  |---|---|---|
  | before | `0x80080483` (LU set) | `0x00000000` |
  | `set_link nic0 off` | `0x80080481` (LU clear) | `0x80000004` (LSC raised) |
  | `set_link nic0 on`, at once | `0x80080481` (still down) | `0x00000000` |
  | 1 s later | `0x80080483` (LU set) | `0x80000004` (LSC raised) |

- So igb tells the guest about a cable pull, and the driver path above turns it into carrier loss (inferred from the cited driver code; not checked in a booted guest).
- QEMU still says its igb "lacks many functionalities available with the actual hardware" ([qemu-igb-doc]), as #14 noted. Link status is not one of the gaps.

### 1.3 virtio-net

- QEMU side. `virtio_net_set_link_status` clears or sets `VIRTIO_NET_S_LINK_UP` in the device's status field and sends a config-change interrupt when it changed ([qemu-virtio-net]). The `status` property (`VIRTIO_NET_F_STATUS`) is on by default ([qemu-virtio-net]). With vhost-net, a down link also stops the vhost backend ([qemu-virtio-net] `virtio_net_vhost_status`).
- Guest side. `virtnet_config_changed_work` reads the status field. With link up gone it calls `netif_carrier_off()` and stops the transmit queues. With it back it calls `netif_carrier_on()` ([linux-virtio-net]). Without `VIRTIO_NET_F_STATUS` the driver assumes the link is always up ([linux-virtio-net] `virtnet_probe`), so the lab must not turn `status` off.
- **[tested]** at the hardware level, with a legacy virtio-net NIC in the same VM: the status word read `0x0001` before, `0x0000` after `set_link nic1 off`, and `0x0001` at once after `set_link nic1 on`.

### 1.4 What the HAL sees

- `netif_carrier_off()` and `netif_carrier_on()` are what clear and set `IFF_LOWER_UP`, which netlink reports to user space ([linux-operstates]). Both models end in those calls, so the HAL's upstream detection reads the same signal it reads on hardware.
- Link down is immediate with both. Link up is immediate with virtio-net and takes about 500 ms with igb. A test that checks how the HAL waits for a link should use igb.

### 1.5 Interface names

- udev names a PCI NIC from where it sits, in this order of preference: a firmware on-board index (`eno<N>`), a hotplug slot (`ens<N>`), or the PCI path (`enp<bus>s<slot>`) ([systemd-naming]). The driver doesn't enter into it, so igb and virtio-net get the same name at the same address (inferred from [systemd-naming]).
- A NIC behind a PCIe root port sits at slot 0 of that port's bus. So on `q35`, one `pcie-root-port` per NIC gives `enp1s0`, `enp2s0`, and so on (inferred from [systemd-naming]). #14 already said the lab tool fixes each NIC's PCI address and MAC; that keeps the names stable between runs.
- QEMU can also give a PCI device an ACPI index (`acpi-index=N`), which udev turns into `eno<N>` ([qemu-pci-c], [systemd-naming]). QEMU passes it through its ACPI PCI hotplug code ([qemu-pcihp]). Whether it works for NICs behind root ports on `q35` was not checked **[unverified]**. The path names above don't need it.
- What does differ: `ethtool -i` shows the driver (`igb` or `virtio_net`), and virtio-net reports no speed unless its `speed` and `duplex` properties are set ([qemu-virtio-net]). The HAL should not depend on either.

## 2. The HAL's socket over virtio-vsock

### 2.1 The pieces

```
 one lab instance (unprivileged user + network namespace, vsock "local")
 ---------------------------------------------------------------------
  behaviour suite --unix--> socat UNIX-LISTEN:<run dir>/hal.sock,fork
                                 VSOCK-CONNECT:3:<port>
                                   |  AF_VSOCK, CID 3
                            QEMU -device vhost-vsock-pci,guest-cid=3
                                   |  virtio-vsock
  guest (lab profile):  hal-vsock.socket  ListenStream=vsock::<port>, Accept=yes
                        hal-vsock@.service  socat STDIO UNIX-CONNECT:<HAL socket>
                                   |
                                 the HAL, on its own Unix socket, unchanged
```

### 2.2 Guest side

- systemd reads `vsock:x:y` in `ListenStream=` as CID x, port y, and the CID may be empty ([systemd-socket]). So `ListenStream=vsock::<port>` listens on that port for any CID.
- With `Accept=yes`, each connection starts one instance of a template service with the connection as its standard input and output ([systemd-socket]). That service runs `socat STDIO UNIX-CONNECT:<HAL socket>`.
- `systemd-socket-proxyd` would avoid socat in the guest, but its manual names only IPv4, IPv6 and Unix sockets ([systemd-proxyd]). An inherited vsock listener is not promised **[unverified]**.
- Varlink here is a plain byte stream. The HAL crate uses `zlink-core` without its `std` feature, which is the part that passes file descriptors (workspace `Cargo.toml`). Nothing is lost over vsock, and the HAL needs no change.
- Both units go in the lab mkosi profile for the behaviour suite only. The shipped image carries nothing test-only (`docs/design/testing.md`). The guest kernel needs the virtio vsock transport (`vmw_vsock_virtio_transport`); whether Debian 13's kernel loads it without help was not checked **[unverified]**.

### 2.3 QEMU and `/dev/vhost-vsock`

- QEMU's `vhost-vsock-pci` device opens `/dev/vhost-vsock`, or takes an already-open descriptor through its `vhostfd` property, and needs `guest-cid` greater than 2 ([qemu-vhost-vsock]).
- systemd's udev rules give `/dev/vhost-vsock` to group `kvm`, with the same mode as `/dev/kvm` ([systemd-udev]). Upstream's default mode is `0666` ([systemd-meson]); Ubuntu 24.04 ships `0660` **[tested]**. So a user who can use `/dev/kvm` can use `/dev/vhost-vsock`.
- **[tested]** QEMU with KVM and `vhost-vsock-pci` started inside `unshare -Urn` (a new unprivileged user and network namespace). The supplementary `kvm` group still grants access inside it.
- The kernel ties each vhost-vsock VM to the network namespace of the process that opened `/dev/vhost-vsock` ([linux-vhost-vsock] `vhost_vsock_dev_open`). So QEMU must open it inside the instance's namespace, or be handed a descriptor opened there.

### 2.4 CIDs and namespaces

- **Before Linux 7.0** vsock ignores network namespaces. CIDs are one pool for the whole host. A second VM with a used CID fails: QEMU prints "unable to set guest cid: Address already in use" **[tested]**, from the kernel's `EADDRINUSE` ([linux-vhost-vsock]). The lab tool then picks a CID per instance and retries on that error. Any process on the host can connect to any guest.
- **Since Linux 7.0** each network namespace has a vsock mode, "global" or "local" ([linux-af-vsock-7.0]). `/proc/sys/net/vsock/ns_mode` shows it, and a new namespace takes its mode from its parent's `child_ns_mode`, which can be written once ([linux-af-vsock]):
  - global: one host-wide pool of CIDs, reachable from every global namespace, as before;
  - local: CIDs private to the namespace, reachable only from inside it.
- The host's own namespace is global, and its `child_ns_mode` stays global unless the host's root changes it ([linux-af-vsock]). An unprivileged user can't make the lab namespace local directly. But the owner of a user namespace can write `child_ns_mode` in its own network namespace, and a namespace nested inside it is then local **[tested]**.
- **[tested]** on kernel 7.0: in `unshare -Urn`, write `local` to `/proc/sys/net/vsock/child_ns_mode`, then `unshare -n`. The nested namespace reports `local`. QEMU there took CID 3 and CID 48211 while a global VM on the host held 48211 too. From inside, connecting to CID 3 reached the VM. From the outer namespace and from the host, it gave "No such device".
- The sysctl files appear only once the `vsock` module is loaded. Opening `/dev/vhost-vsock` or an `AF_VSOCK` socket loads it on demand **[tested]**. The lab tool should do one of those before it reads or writes the mode.
- So for lab v1, build an instance as two namespaces: an outer user and network namespace that only sets `child_ns_mode=local`, and the instance's network namespace inside it, with the bridges, taps, QEMU and the host-side forwarder. Every instance then uses CID 3, and nothing outside the instance can reach the HAL. On a host kernel older than 7.0 the lab tool falls back to picking CIDs. Clients are namespaces nested further in, and vsock doesn't touch them.

### 2.5 Host side

- Connecting is an ordinary `AF_VSOCK` stream socket to (CID, port) ([linux-vsock-7]). In local mode the connecting process must be in the same network namespace as QEMU ([linux-af-vsock]).
- socat speaks `VSOCK-CONNECT:<cid>:<port>` and `VSOCK-LISTEN:<port>` **[tested]** (`socat -h`, socat 1.8.0). So `socat UNIX-LISTEN:<run dir>/hal.sock,fork VSOCK-CONNECT:3:<port>`, started by the lab tool inside the instance, gives the suite a Unix socket, and the suite connects with `Endpoint::Unix`. No code of ours is needed.
- A Unix socket path must be shorter than 108 bytes (`crates/hal/src/varlink/transport.rs`). QEMU refused a monitor socket under a deep temporary directory for that reason **[tested]**. Keep the lab's run directory short.
- Later, `Endpoint` could learn a `vsock:CID:PORT` form and drop socat on the host. Nothing needs that yet.
- Any process that can reach the guest's CID can call the HAL. Local mode keeps that inside the instance. In global mode (older kernels) any process of any user on the host can; that is acceptable for a test VM, not for an image.

### 2.6 Not chosen: vhost-user-vsock

- QEMU's `vhost-user-vsock-pci` hands the device to an outside daemon over a Unix socket ([qemu-vhost-user-vsock]). rust-vmm's `vhost-device-vsock` is such a daemon. Its Unix socket backend maps guest vsock ports to Unix sockets on the host: the host connects and sends `CONNECT <port>\n`, after Firecracker's design ([vhost-device-vsock]).
- It needs no `/dev/vhost-vsock` and no host-wide CIDs. But it adds a daemon per VM, needs shared guest memory (`memory-backend-memfd`), and has its own handshake ([vhost-device-vsock]). It is not in Ubuntu 24.04's archive **[tested]** (`apt-cache policy`). vhost-vsock with local mode gives the same isolation with less, so it isn't needed for lab v1.

## Answers for the map

1. igb reports carrier loss on `set_link off`, and so does virtio-net. The lab may use either. Keep virtio-net as the default and use igb where a test wants an Intel driver's link-up delay. Neither model decides the name: put each NIC behind its own PCIe root port on `q35` at a fixed address, and the guest sees `enp1s0`, `enp2s0`.
2. QEMU uses `vhost-vsock-pci`, opened inside the lab namespace with the user's `kvm` group. The instance is a local-mode vsock namespace nested in an outer one (Linux 7.0 and later), so every instance uses CID 3 and nothing outside reaches it; older kernels fall back to picking a free CID. In the guest, a lab-profile socket unit on `vsock::<port>` runs `socat` to the HAL's socket. On the host, `socat` inside the instance turns CID 3 into a Unix socket for the suite. No forwarder of our own.

## Still open

- Check carrier loss in a booted Debian 13 guest with both models, once the lab can boot one. The driver path is read from source here, not watched.
- Whether `acpi-index` works on `q35` NICs behind root ports, if anyone wants `eno` names.
- Whether Debian 13's kernel loads the virtio vsock transport by itself.

## Sources

- [qemu-qapi-net] QEMU QMP `set_link`: https://gitlab.com/qemu-project/qemu/-/blob/master/qapi/net.json
- [qemu-net-c] QEMU `net/net.c` (`net_client_set_link`, `qmp_set_link`, `qemu_send_packet_async`): https://gitlab.com/qemu-project/qemu/-/blob/master/net/net.c
- [qemu-igb-c] QEMU `hw/net/igb.c` (`igb_set_link_status`): https://gitlab.com/qemu-project/qemu/-/blob/master/hw/net/igb.c
- [qemu-igb-core] QEMU `hw/net/igb_core.c` (`igb_core_set_link_status`, `igb_autoneg_timer`): https://gitlab.com/qemu-project/qemu/-/blob/master/hw/net/igb_core.c
- [qemu-e1000e-core] QEMU `hw/net/e1000e_core.c` (`e1000e_core_set_link_status`): https://gitlab.com/qemu-project/qemu/-/blob/master/hw/net/e1000e_core.c
- [qemu-e1000x-h] QEMU `hw/net/e1000x_common.h` (`e1000x_update_regs_on_link_down`): https://gitlab.com/qemu-project/qemu/-/blob/master/hw/net/e1000x_common.h
- [qemu-e1000x-c] QEMU `hw/net/e1000x_common.c` (`e1000x_restart_autoneg`): https://gitlab.com/qemu-project/qemu/-/blob/master/hw/net/e1000x_common.c
- [qemu-igb-doc] QEMU igb device: https://gitlab.com/qemu-project/qemu/-/blob/master/docs/system/devices/igb.rst
- [qemu-virtio-net] QEMU `hw/net/virtio-net.c` (`virtio_net_set_link_status`, `virtio_net_vhost_status`, properties): https://gitlab.com/qemu-project/qemu/-/blob/master/hw/net/virtio-net.c
- [qemu-pci-c] QEMU `hw/pci/pci.c` (`acpi-index` property): https://gitlab.com/qemu-project/qemu/-/blob/master/hw/pci/pci.c
- [qemu-pcihp] QEMU `hw/acpi/pcihp.c` (acpi-index through ACPI PCI hotplug): https://gitlab.com/qemu-project/qemu/-/blob/master/hw/acpi/pcihp.c
- [qemu-vhost-vsock] QEMU `hw/virtio/vhost-vsock.c` (`/dev/vhost-vsock`, `vhostfd`, `guest-cid`): https://gitlab.com/qemu-project/qemu/-/blob/master/hw/virtio/vhost-vsock.c
- [qemu-vhost-user-vsock] QEMU `hw/virtio/vhost-user-vsock.c`: https://gitlab.com/qemu-project/qemu/-/blob/master/hw/virtio/vhost-user-vsock.c
- [linux-igb-main] Linux `drivers/net/ethernet/intel/igb/igb_main.c` (`igb_msix_other`, `igb_intr`, `igb_has_link`, `igb_watchdog_task`): https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/tree/drivers/net/ethernet/intel/igb/igb_main.c
- [linux-igb-mac] Linux `drivers/net/ethernet/intel/igb/e1000_mac.c` (`igb_check_for_copper_link`): https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/tree/drivers/net/ethernet/intel/igb/e1000_mac.c
- [linux-virtio-net] Linux `drivers/net/virtio_net.c` (`virtnet_config_changed_work`, `virtnet_probe`): https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/tree/drivers/net/virtio_net.c
- [linux-operstates] Linux operational states: https://docs.kernel.org/networking/operstates.html
- [linux-vhost-vsock] Linux `drivers/vhost/vsock.c` (`vhost_vsock_dev_open`, `vhost_vsock_set_cid`): https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/tree/drivers/vhost/vsock.c
- [linux-af-vsock] Linux `net/vmw_vsock/af_vsock.c` (namespace modes, sysctls) and `include/net/af_vsock.h` (`vsock_net_check_mode`): https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/tree/net/vmw_vsock/af_vsock.c
- [linux-af-vsock-7.0] The same file at v7.0, the first release with namespace modes (absent at v6.19): https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/tree/net/vmw_vsock/af_vsock.c?h=v7.0
- [linux-vsock-7] vsock(7): https://man7.org/linux/man-pages/man7/vsock.7.html
- [systemd-naming] systemd.net-naming-scheme(7): https://www.freedesktop.org/software/systemd/man/latest/systemd.net-naming-scheme.html
- [systemd-socket] systemd.socket(5), `ListenStream=` and `Accept=`: https://www.freedesktop.org/software/systemd/man/latest/systemd.socket.html
- [systemd-proxyd] systemd-socket-proxyd(8): https://www.freedesktop.org/software/systemd/man/latest/systemd-socket-proxyd.html
- [systemd-udev] systemd `rules.d/50-udev-default.rules.in`: https://github.com/systemd/systemd/blob/main/rules.d/50-udev-default.rules.in
- [systemd-meson] systemd `meson_options.txt` (`dev-kvm-mode`): https://github.com/systemd/systemd/blob/main/meson_options.txt
- [vhost-device-vsock] rust-vmm vhost-device-vsock README: https://github.com/rust-vmm/vhost-device/blob/main/vhost-device-vsock/README.md
