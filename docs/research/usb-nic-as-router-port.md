# Research: a USB NIC as a router port on Debian 13

Research date: 2026-11-30. Ticket: #69, on the map for the Debian HAL (#65). Scope: what a USB Ethernet adapter needs to serve as port 2 on the alpha's box, a NUC-class x86 box with one on-board Intel NIC, running Debian 13 (trixie).

**Question.** Which USB NIC chips work on Debian 13 without out-of-tree drivers? Do they report carrier reliably? How does the adapter get a stable name the HAL can map to port 2? What happens on unplug and replug? What must a router turn off in USB power management?

Markers:

- Claims from kernel or systemd source cite the file and branch. Kernel code was read on `linux-6.12.y` (the series Debian 13 ships) and on mainline (7.4-rc5) on the research date. systemd code and man pages were read at tag `v257` (Debian 13 ships 257.13).
- **[weak signal]**: a forum post or a single user report. It shows that something can happen, not how often.
- **[unverified]**: no primary source found.
- **[inference]**: follows from the cited code, but I didn't test it.

---

## TL;DR

- **Debian 13 runs the 6.12 LTS kernel** (`linux-image-amd64` 6.12.118-1). The in-tree drivers `r8152`, `ax88179_178a`, `cdc_ncm` and `cdc_ether` are all built as modules. No out-of-tree driver is needed for RTL8153, RTL8153B, RTL8156, RTL8156B or AX88179.
- **Realtek firmware is optional but wanted.** `r8152` loads PHY and MAC patches from `rtl_nic/rtl815*.fw` and keeps working without them. Debian ships all seven files in `firmware-realtek`, which is in `non-free-firmware`, so the mkosi image must list that package explicitly.
- **RTL8157 (5G) and RTL8159 (10G) are not in 6.12.** They arrived in mainline 7.1 and 7.2. Only the trixie-backports kernel has them. Leave them out of the alpha.
- **Recommended chips:** RTL8156B/BG for 2.5G and RTL8153/8153B for 1G, both on `r8152`. AX88179 (the original, not the A variant) is a workable 1G second choice. Avoid the first RTL8156 (A) revision. See [section 7](#7-recommendation).
- **Carrier is reported by interrupt, and only while the interface is up.** Both `r8152` and the usbnet drivers poll the adapter's interrupt endpoint from `open` to `close`. The HAL must keep every port administratively up, even an unused one, or it won't see a cable go in.
- **The default name follows the USB socket**, for example `enp0s20f0u2`. It changes if the adapter moves to another socket, goes through a hub, or falls back to USB 2 on a different root-hub port. The MAC name (`enx…`) follows the adapter instead, but only when the adapter has a real burned-in MAC.
- **Unplug destroys the network interface.** Addresses, routes, qdiscs and bridge membership go with it. Replug creates a new interface with a new ifindex. networkd reconfigures it by itself. nftables rules must match by `iifname`, not `iif`. Kea only re-detects interfaces on a reconfigure, so the HAL must reload it.
- **A USB reset is a replug for usbnet drivers.** `r8152` survives a USB reset with the same interface. `ax88179_178a` and `cdc_ncm` have no reset hooks, so the USB core unbinds and rebinds them, and the interface vanishes and comes back.
- **Autosuspend is off by default** for USB NICs on Debian: the kernel starts `power/control` at `on` for everything but hubs, and systemd's hwdb lists no Realtek or ASIX NIC. The HAL should still pin it to `on` with a udev rule. USB Link Power Management (LPM) is the known Tx-timeout trigger on RTL8153; the kernel already disables it for `0bda:8153` but not for `0bda:8156`.

---

## 1. What Debian 13 ships

| Item | Debian 13 | Source |
|---|---|---|
| Kernel | 6.12 LTS, `linux-image-amd64` 6.12.118-1 | [packages.debian.org](https://packages.debian.org/trixie/linux-image-amd64) |
| Backports kernel | 7.3.4-1~bpo13+1 | [sources.debian.org](https://sources.debian.org/src/linux/) |
| `CONFIG_USB_RTL8152`, `CONFIG_USB_NET_AX88179_178A`, `CONFIG_USB_NET_CDC_NCM`, `CONFIG_USB_NET_CDCETHER` | all `=m` | [debian/config/config](https://sources.debian.org/src/linux/6.12.117-1/debian/config/config/) |
| `firmware-realtek` | 20250410-2, section `non-free-firmware` | [packages.debian.org](https://packages.debian.org/trixie/firmware-realtek) |
| Realtek NIC firmware in it | `rtl8153a-2/3/4.fw`, `rtl8153b-2.fw`, `rtl8153c-1.fw`, `rtl8156a-2.fw`, `rtl8156b-2.fw` | [file list](https://packages.debian.org/trixie/all/firmware-realtek/filelist) |
| systemd | 257.13-1~deb13u1 | [sources.debian.org](https://sources.debian.org/src/systemd/) |

### 1.1 Firmware is a patch, not a requirement

`r8152` asks for one firmware file per chip revision (`rtl_fw_init()` in [r8152.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/r8152.c?h=linux-6.12.y)). If `request_firmware()` fails, it logs `unable to load firmware patch … ` and `rtl8152_apply_firmware()` returns without doing anything. The device still comes up. The 6.12 driver's file list matches Debian's package exactly: `MODULE_FIRMWARE` names the same seven files.

What the patches fix is not documented. Realtek ships them, and a 2024 fix ("r8152: fix the firmware doesn't work", [8487b4af59d4](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=8487b4af59d4)) shows the loader itself once had bugs. It is in 6.12.y. So include `firmware-realtek` in the image. It is in `non-free-firmware`, which a Debian image only gets when the build names that component.

A Debian bug about an RTL8156BG that enumerated but passed no packets on 6.5 ([#1053117](https://bugs.debian.org/1053117)) was closed in 2025 as stale, with no cause found. The reporter suspected missing firmware. In 6.12 that revision (`RTL_VER_15`) loads `rtl8156b-2.fw`, which Debian now ships.

### 1.2 The driver picks its own USB configuration

Many Realtek adapters offer two USB configurations: a vendor one for `r8152` and a class one (CDC NCM or ECM) for the generic drivers. Since 2023, `r8152` registers a USB device driver, `r8152-cfgselector`, whose `choose_configuration()` picks the vendor configuration whenever `r8152` knows the chip revision ([aa4f2b3e418e](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=aa4f2b3e418e), fixed for unknown revisions in [46590b545df6](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=46590b545df6)). Both are in 6.12. An unknown revision is left to `cdc_ncm` or `cdc_ether`.

`ax88179_178a` binds only the vendor-specific interface since 2022 ([c67cc4315a8e](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=c67cc4315a8e)). An ASIX adapter that boots in CDC mode is handled by `cdc_ether` or `cdc_ncm` instead.

This matters for naming: the systemd name includes the configuration number when it is not 1 ([section 4](#4-a-stable-name-for-port-2)). A kernel change that moves a device from one driver to the other can change its interface name.

---

## 2. Chips: support and known trouble

`r8152` revisions and the chips behind them, from `rtl_ops_init()` and `rtl_fw_init()` in [r8152.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/r8152.c?h=linux-6.12.y):

| Chip | Speed | Driver on 6.12 | Revisions | Firmware file | Known trouble |
|---|---|---|---|---|---|
| RTL8152 / 8152B | 100M | `r8152` | `RTL_VER_01/02/07` | none | Too slow for a router port. |
| RTL8153 | 1G | `r8152` | `RTL_VER_03`–`06` | `rtl8153a-2/3/4.fw` | Tx timeouts with USB LPM. The kernel sets `USB_QUIRK_NO_LPM` for the generic ID `0bda:8153` ([75d7676ead19](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=75d7676ead19), [kernel bug 198931](https://bugzilla.kernel.org/show_bug.cgi?id=198931)). A Lenovo-ID variant got the same quirk ([0ad3bd562bb9](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=0ad3bd562bb9)). |
| RTL8153B | 1G | `r8152` | `RTL_VER_08/09` | `rtl8153b-2.fw` | A series of power-saving fixes in 2020 (U1/U2, U2P3, flow control). All long in 6.12. |
| RTL8153C | 1G | `r8152` | `RTL_VER_14` | `rtl8153c-1.fw` | None found. |
| RTL8156 (A) | 2.5G | `r8152` | `RTL_VER_10/11` | `rtl8156a-2.fw` | Lost packets from broken flow control, fixed in 2023 ([8ceda6d5a1e5](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=8ceda6d5a1e5)). Units of some registers were wrong until 2022 ([6dc4df12d741](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=6dc4df12d741)). Units shipped before 2021 flood the host with a notification every 32 ms in CDC mode, filtered in `cdc_ncm_status()` ([cdc_ncm.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/cdc_ncm.c?h=linux-6.12.y)). |
| RTL8156B / 8156BG | 2.5G | `r8152` | `RTL_VER_12/13/15` | `rtl8156b-2.fw` | Slow throughput on old kernels ([kernel bug 213685](https://bugzilla.kernel.org/show_bug.cgi?id=213685), not readable on the research date). Sudden link loss on an ARM board with repeated xHCI resets [weak signal] ([Banana Pi forum](https://forum.banana-pi.org/t/bpi-r2-pro-rtl8156b-usb-3-0-to-2-5gbe-sudden-loss-of-link/15511)). |
| RTL8157 | 5G | not in 6.12 | `RTL_VER_16` | `rtl8157-1.fw` (not in Debian 13) | Added in 7.1 ([fd3c7d080df5](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=fd3c7d080df5)). Firmware lockup under sustained TX with scatter-gather, on the out-of-tree driver ([netdev, 2025-12-21](https://lists.openwall.net/netdev/2025/12/21/39)). |
| RTL8159 | 10G | not in 6.12 | `RTL_VER_17` | `rtl8159-1.fw`, needed above 5G | Added in 7.2 ([ad2a55b63b41](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=ad2a55b63b41), [a51e171e176c](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=a51e171e176c)). |
| ASIX AX88179 / AX88178A | 1G | `ax88179_178a` | — | none | A run of regressions in 6.6–6.9 after a reset rework: the MAC stayed marked random ([2e91bb99b9d4](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=2e91bb99b9d4)), and the link did not come back after a down/up ([ecf848eb934b](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=ecf848eb934b)). Both fixed before 6.12. In 2026, frames got two extra bytes ([9b6c20f78847](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=9b6c20f78847)) and an skb leaked on TX under memory pressure ([1f428e309473](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=1f428e309473)). Both are backported to 6.12.y ([log](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/log/drivers/net/usb/ax88179_178a.c?h=linux-6.12.y)). |
| ASIX AX88179A / AX88772D | 1G | `cdc_ncm` or `cdc_ether` [unverified] | — | — | `ax88179_178a` won't bind their CDC interface (see 1.2). Their behaviour on the generic drivers was not researched. |

### 2.1 Drops and hangs under sustained load

The common failure is a **Tx timeout**: the netdev watchdog sees no TX progress and the driver resets the device.

- **USB LPM on RTL8153.** Docks and plain dongles stopped passing traffic with repeated `Tx timeout`. Everyone who set `usbcore.quirks=0bda:8153:k` reported it fixed. That became the built-in quirk ([75d7676ead19](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=75d7676ead19)).
- **A false watchdog.** On a full TX queue, `r8152` did not update the queue's `trans_start`, so the watchdog fired at once. Fixed in January 2026 ([833dcd75d54f](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=833dcd75d54f)). It reached 6.12.y on 2026-03-04 ([log](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/log/drivers/net/usb/r8152.c?h=linux-6.12.y)), so Debian 13's current kernel has it.
- **A deadlock on resume-time reset**, fixed in 2026 ([6d06bc83a5ae](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=6d06bc83a5ae)), also in 6.12.y. It hits only after system suspend, which a router doesn't do.
- **Hardware lockups the kernel can't fix.** A January 2026 report: an RTL8153 behind a USB-C hub, on 6.12 and 6.18, failed register reads, then xHCI setup timeouts, a Tx timeout and a USB disconnect. The USB maintainer read it as the device locking up, said there is nothing the kernel can do, and asked whether it was overheating ([netdev, 2026-01-27](https://lists.openwall.net/netdev/2026/01/27/232)). Similar weekly drops on RTL8153 docks are in [kernel bug 198931](https://bugzilla.kernel.org/show_bug.cgi?id=198931). Reports of 2.5G Realtek adapters resetting depending on which port of a laptop they sit in [weak signal] ([Framework forum](https://community.frame.work/t/tracking-framework-13-amd-supplied-realtek-usb-c-2-5gbit-nic-frequent-resets-in-left-hand-extension-slots/42160)).
- **Self-healing in r8152.** On a Tx timeout, `rtl8152_tx_timeout()` queues a USB reset. On failed register access it queues a reset too, up to `REGISTER_ACCESS_MAX_RESETS` times, then gives up and logs `Tried to reset … times; giving up` ([r8152.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/r8152.c?h=linux-6.12.y)). After that the adapter stays dead until it is replugged or its USB port is power-cycled.

So no chip is free of reports. The kernel side is in good shape on 6.12. What is left is hardware: the dongle, its heat, the hub between it and the box, and USB link power states.

---

## 3. Carrier reporting

### 3.1 How each driver learns the link state

- **`r8152`.** The adapter sends link changes on its interrupt endpoint. `intr_callback()` sets `RTL8152_LINK_CHG` when the `INTR_LINK` bit disagrees with the current carrier, and `set_carrier()` then calls `netif_carrier_on()` or `netif_carrier_off()` ([r8152.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/r8152.c?h=linux-6.12.y)). In 6.12 the state comes from the `PLA_PHYSTATUS` register.
- **`ax88179_178a`.** `ax88179_status()` reads `AX_INT_PPLS_LINK` from the interrupt data and calls `usbnet_link_change()` when it differs from the carrier ([ax88179_178a.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/ax88179_178a.c?h=linux-6.12.y)). Link-up goes through a link reset first. Link-down drops carrier at once ([usbnet.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/usbnet.c?h=linux-6.12.y)).
- **`cdc_ncm`.** The device sends `USB_CDC_NOTIFY_NETWORK_CONNECTION`. `cdc_ncm_status()` forwards it only when the state changes, which tames the early RTL8156's flood ([cdc_ncm.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/cdc_ncm.c?h=linux-6.12.y)).

All three report carrier through the normal kernel path, so netlink `RTM_NEWLINK` events with `IFF_LOWER_UP` reach the HAL the same way as for the on-board NIC.

### 3.2 Only while the interface is up

`r8152` submits its interrupt URB in `rtl8152_open()` and kills it in `rtl8152_close()`. usbnet does the same in `usbnet_open()` and `usbnet_stop()` (same files). While the interface is down, nobody reads the endpoint and the carrier is not tracked.

So the HAL must set every port up, including ports that carry nothing yet, to see a cable plugged in. This matters for upstream detection on any port.

### 3.3 Known carrier bugs

- **ax88179 after down/up.** On 6.6 to 6.9 the link didn't recover after `ip link set down` then `up` ([ecf848eb934b](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=ecf848eb934b)). Fixed before 6.12.
- **r8152 speed after link-up, on newer kernels.** A 2025 change made the generic MII helper report `SPEED_UNKNOWN` when the latched `BMSR` link bit is low ([f6f2e946aa4d](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=f6f2e946aa4d)). `r8152` didn't read `BMSR`, so right after link-up the speed could show as unknown. The fix makes `set_carrier()` use `BMSR` ([85b4bc79dde7](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=85b4bc79dde7), mainline 7.4, already in 6.18.y). 6.12.y has neither the change nor the fix, so Debian 13's kernel is not affected. A trixie-backports kernel may be, until its stable series picks the fix up. Carrier itself was right throughout. Only the reported speed was wrong.

### 3.4 What networkd does on carrier loss

By default systemd-networkd **drops both static and dynamic configuration when carrier is lost**: `IgnoreCarrierLoss=` defaults to the value of `ConfigureWithoutCarrier=`, which defaults to false ([systemd.network(5), v257](https://github.com/systemd/systemd/blob/v257/man/systemd.network.xml)). A LAN port would lose its address every time a client's cable is pulled. The HAL's `.network` files for LAN ports should set `ConfigureWithoutCarrier=yes` (which also turns on `IgnoreCarrierLoss=`), and decide per role what an upstream port does. This holds for the on-board NIC too.

---

## 4. A stable name for port 2

### 4.1 What Debian names a USB NIC by default

Debian 13 uses systemd's `99-default.link` ([v257](https://github.com/systemd/systemd/blob/v257/network/99-default.link)):

```ini
[Link]
NamePolicy=keep kernel database onboard slot path
AlternativeNamesPolicy=database onboard slot path mac
MACAddressPolicy=persistent
```

For a USB device, `names_usb()` builds the slot and path names from the PCI address of the USB host controller plus a USB part ([udev-builtin-net_id.c, v257](https://github.com/systemd/systemd/blob/v257/src/udev/udev-builtin-net_id.c)). Onboard names come only from PCI firmware data, so a USB NIC on a host controller with no slot number gets its **path name**, for example `enp0s20f0u2`. The USB part is ([systemd.net-naming-scheme(7), v257](https://github.com/systemd/systemd/blob/v257/man/systemd.net-naming-scheme.xml)):

- `u<port>` for each hub on the way, so a hub adds a second `u` part (`…u2u1`).
- `c<config>` only when the configuration is not 1, and `i<interface>` only when the interface is not 0 (`get_usb_specifier()`).
- No name at all if it would pass 15 characters.

The MAC name `enx<mac>` is set as an alternative name only (the `mac` policy is in `AlternativeNamesPolicy`, not in `NamePolicy`).

### 4.2 When the default name changes

- **Another socket or a hub.** The port chain changes, so the name changes.
- **USB 2 fallback.** An xHCI controller registers separate root hubs for USB 2 and USB 3, numbered on their own. udev's `ID_PATH` includes the root hub's USB revision (`usbv2-0:…` or `usbv3-0:…`) for exactly this reason ([udev-builtin-path_id.c, v257](https://github.com/systemd/systemd/blob/v257/src/udev/udev-builtin-path_id.c), [systemd#19406](https://github.com/systemd/systemd/issues/19406)). The interface name doesn't include it. An adapter that enumerates at USB 2 on a bad cable or socket sits on another root-hub port, and its name may change [inference].
- **Another USB configuration.** A device bound in configuration 2 gets a `c2` suffix (section 1.2).

### 4.3 Matching it with a .link file

A `.link` file can match a device and set `Name=` ([systemd.link(5), v257](https://github.com/systemd/systemd/blob/v257/man/systemd.link.xml)):

- **Order.** Only the first matching file in lexical order applies, so a custom file must sort before `99-default.link`.
- **Precedence.** `Name=` only takes effect when `NamePolicy=` is unset, empty, or all its policies fail. A custom file sets `Name=` and leaves `NamePolicy=` out.
- **Names to avoid.** Don't use names the kernel itself hands out (`eth0`). Use another prefix, like `lan0` or `port2`.
- **When it applies.** Only when udev processes the device's `add` event. A changed file needs a replug or `udevadm trigger --action add` with the link down.
- **Match keys.** `Path=` matches `ID_PATH` (the socket). `MACAddress=` and `PermanentMACAddress=` match the adapter. `Driver=` matches the bound driver. `Property=` matches any udev property.

### 4.4 MAC matching only works with a real MAC

- `r8152` reads the MAC from the chip. If it isn't valid, it calls `eth_hw_addr_random()` and the address changes on every plug (`determine_ethernet_addr()` in [r8152.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/r8152.c?h=linux-6.12.y)). `ax88179_178a` does the same when its EEPROM has no address ([2e91bb99b9d4](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=2e91bb99b9d4)).
- With `MACAddressPolicy=persistent`, systemd replaces a random MAC with one that stays stable for the machine and device, derived from the `ID_NET_NAME_*` properties ([systemd.link(5)](https://github.com/systemd/systemd/blob/v257/man/systemd.link.xml)). That address follows the socket, not the adapter, so matching on it is no better than matching the path.
- `r8152` can also take a "pass-through" MAC from ACPI on some Dell and Lenovo docks and marks it `NET_ADDR_STOLEN` ([cb6cf0820f22](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/commit/?id=cb6cf0820f22)). A NUC-class box has no such ACPI object [inference].

### 4.5 What this means for the HAL

The two keys fail in different ways. The path breaks when the adapter moves to another socket. The MAC breaks when the adapter is replaced, and never works for an adapter without a real MAC.

The HAL doesn't need to rename the interface at all. It can keep the default name and hold the map "port 2 = the USB NIC at this `ID_PATH`" (or "with this permanent MAC") as data, then resolve the kernel name and ifindex at runtime from udev or netlink. Whether the map is a fixed fact of the hardware model or something found at first boot is for the contract grilling (#70). On the alpha's box the USB NIC is part of the hardware, so matching by its USB 3 `ID_PATH` is the closer fit. An adapter that shows up at USB 2 instead runs at 480 Mb/s at most, so the HAL can report that as a fault rather than try to match it. A `.link` file with `Name=port2` is the alternative if a fixed name is wanted in nftables and networkd files.

---

## 5. Unplug and replug while the HAL runs

### 5.1 What the kernel does

- **Unplug.** `rtl8152_disconnect()` and `usbnet_disconnect()` call `unregister_netdev()` ([r8152.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/r8152.c?h=linux-6.12.y), [usbnet.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/usbnet.c?h=linux-6.12.y), 6.12.y). The interface is gone. Its addresses, routes, qdiscs (so rate limits) and bridge membership go with it [inference: they belong to the net device].
- **Replug.** A new net device is registered with a new ifindex. udev names it again by the rules in section 4. Carrier comes up only after networkd or the HAL sets it up and the PHY negotiates.
- **A USB reset counts as a replug for usbnet drivers.** When a driver has no `pre_reset` and `post_reset` methods, `usb_reset_device()` unbinds it and binds it again ([hub.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/usb/core/hub.c?h=linux-6.12.y)). `ax88179_178a` and `cdc_ncm` have neither ([ax88179_178a.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/ax88179_178a.c?h=linux-6.12.y), [cdc_ncm.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/cdc_ncm.c?h=linux-6.12.y)), so any reset makes the interface vanish and return. `r8152` has both, and its `rtl8152_post_reset()` restarts RX, TX and the interrupt URB on the same net device. Its Tx-timeout recovery keeps the interface and its ifindex.

### 5.2 What each piece on top does

- **systemd-networkd** configures links as they appear, by matching `.network` files again. Nothing is needed beyond files that match by name or path.
- **nftables.** `iif` compares an interface index fixed when the rule is loaded. The nftables wiki says not to use it for interfaces that are created and destroyed, and `iifname` compares the name at packet time ([nftables wiki](https://wiki.nftables.org/wiki-nftables/index.php/Matching_packet_metainformation)). Rules for a USB port must use `iifname` and `oifname`.
- **Kea.** It binds its sockets per interface at startup and re-detects interfaces "at each reconfiguration" ([Kea 3.0 ARM, Interface Configuration](https://kea.readthedocs.io/en/kea-3.0.0/arm/dhcp4-srv.html#dhcp4-interface-configuration)). The manual says nothing about noticing a new interface on its own, so the HAL should send `config-reload` after a replug [inference]. `service-sockets-max-retries` (default 0) lets Kea retry a socket that failed to open.
- **dnsmasq.** `--bind-dynamic` listens on matching interfaces as they come and go ([dnsmasq(8)](https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html)). Which DHCP server the Debian HAL uses is still open (`hal.md`, Out of scope).
- **Qdiscs for rate limits** must be applied again by the HAL, because they died with the device.

### 5.3 What the HAL should do

Treat the USB port as a port that can be absent. Watch netlink for the link and udev for the device. On removal, report port 2 as having no link. On a new link that matches port 2's path or MAC, re-apply what belongs to the device itself (qdiscs, Kea reload) and re-run the per-port upstream probe on carrier up, exactly as on a cable plug. A USB NIC may also enumerate a few seconds after the on-board NIC at boot, so the same path covers boot.

---

## 6. Power management

### 6.1 Runtime autosuspend is off by default

- The kernel initialises `power/control` to `on`, which forbids autosuspend, for every USB device except hubs ([power-management.rst, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/Documentation/driver-api/usb/power-management.rst?h=linux-6.12.y)). `usbcore.autosuspend` (default 2 s) only sets the idle delay used once something enables it ([kernel-parameters.txt](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/Documentation/admin-guide/kernel-parameters.txt?h=linux-6.12.y)).
- systemd's `60-autosuspend.rules` writes `auto` only for devices its hwdb lists with `ID_AUTOSUSPEND=1`. Version 257's `60-autosuspend.hwdb` lists no Realtek (`0bda`) or ASIX (`0b95`) device ([rules](https://github.com/systemd/systemd/blob/v257/rules.d/60-autosuspend.rules), [hwdb](https://github.com/systemd/systemd/blob/v257/hwdb.d/60-autosuspend.hwdb)).
- `r8152`, `ax88179_178a` and `cdc_ncm` declare `supports_autosuspend = 1` but don't enable it themselves (no `usb_enable_autosuspend()` call in any of them).

So on a plain Debian image, nothing autosuspends a USB NIC. Tools like TLP or powertop would, and the image shouldn't have them. A udev rule that sets `power/control` to `on` for the port's device is cheap insurance against a later package changing that.

### 6.2 USB Link Power Management

USB 3 LPM (the U1 and U2 link states) is the known cause of RTL8153 Tx timeouts (section 2.1). The kernel disables it for `0bda:8153` with `USB_QUIRK_NO_LPM` ([quirks.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/usb/core/quirks.c?h=linux-6.12.y)), and all three drivers set `disable_hub_initiated_lpm = 1`. There is no quirk for RTL8156 (`0bda:8156`) or AX88179 (`0b95:1790`). If an adapter shows Tx timeouts, the documented switch is `usbcore.quirks=<vid>:<pid>:k` on the kernel command line, where `k` is `USB_QUIRK_NO_LPM` ([kernel-parameters.txt](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/Documentation/admin-guide/kernel-parameters.txt?h=linux-6.12.y)). Whether to set it by default for the alpha's adapter is a judgement call. It costs a little idle power and removes a known failure mode.

### 6.3 On-chip power saving

`r8152` enables Energy-Efficient Ethernet by default (`tp->eee_en = true` in `rtl_ops_init()`, [r8152.c, 6.12.y](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/r8152.c?h=linux-6.12.y)). No primary source ties EEE to link drops on these chips. It can be turned off with `ethtool --set-eee <if> eee off` if a peer misbehaves [unverified as a problem].

---

## 7. Recommendation

- **For 2.5G: an RTL8156B or RTL8156BG adapter** (USB ID `0bda:8156`, revisions `RTL_VER_12/13/15`). It runs on `r8152` in vendor mode on 6.12, Debian ships its firmware, and `r8152` keeps the interface through a USB reset. Check the revision after plugging in: `r8152` logs it, and the loaded firmware name tells A from B. Avoid the first RTL8156 (A) revision: it had the flow-control packet loss and the notification flood.
- **For 1G: an RTL8153 or RTL8153B adapter** on the generic ID `0bda:8153`, which gets the NO_LPM quirk built in. It is the most exercised USB NIC in the kernel. An AX88179 is a workable second choice, but a USB reset makes its interface vanish and return, which is more work for the HAL.
- **Avoid for the alpha:** RTL8157 and RTL8159 (not in 6.12, and firmware not in Debian 13), AX88179A and AX88772D (they fall to generic drivers), and anything with an unknown revision (it falls to `cdc_ncm`, and its name may gain a `c2` suffix).
- **Plug it straight into a rear USB 3 socket on the box, without a hub.** Most hardware failure reports above involve hubs or docks.
- **In the image:** include `firmware-realtek`; set the port's `power/control` to `on` with a udev rule; consider `usbcore.quirks=0bda:8156:k` for an RTL8156B port.
- **In the HAL:** keep all ports up; set `ConfigureWithoutCarrier=yes` on LAN ports; match nftables rules by name; map port 2 by `ID_PATH` (or MAC) as data; treat removal and re-add as normal events and re-apply qdiscs and the DHCP server on re-add.
- **Test on the real box:** a sustained iperf3 run in both directions for several hours, cable pulls during traffic, and replug during traffic, watching `dmesg` for `Tx timeout`, `reset SuperSpeed USB device` and `giving up`. No source gives failure rates, so this is the only way to know the chosen dongle.

---

## Sources

Primary:

- Linux 6.12.y: [r8152.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/r8152.c?h=linux-6.12.y), [ax88179_178a.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/ax88179_178a.c?h=linux-6.12.y), [cdc_ncm.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/cdc_ncm.c?h=linux-6.12.y), [cdc_ether.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/cdc_ether.c?h=linux-6.12.y), [usbnet.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/net/usb/usbnet.c?h=linux-6.12.y), [hub.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/usb/core/hub.c?h=linux-6.12.y), [quirks.c](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/usb/core/quirks.c?h=linux-6.12.y), [power-management.rst](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/Documentation/driver-api/usb/power-management.rst?h=linux-6.12.y), [kernel-parameters.txt](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/Documentation/admin-guide/kernel-parameters.txt?h=linux-6.12.y)
- Linux 6.12.y history: [r8152.c log](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/log/drivers/net/usb/r8152.c?h=linux-6.12.y), [ax88179_178a.c log](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/log/drivers/net/usb/ax88179_178a.c?h=linux-6.12.y)
- Mainline commits, as linked inline.
- Debian: [linux-image-amd64](https://packages.debian.org/trixie/linux-image-amd64), [firmware-realtek](https://packages.debian.org/trixie/firmware-realtek) and its [file list](https://packages.debian.org/trixie/all/firmware-realtek/filelist), [kernel config](https://sources.debian.org/src/linux/6.12.117-1/debian/config/config/), [bug #1053117](https://bugs.debian.org/1053117)
- systemd v257: [systemd.net-naming-scheme(7)](https://github.com/systemd/systemd/blob/v257/man/systemd.net-naming-scheme.xml), [systemd.link(5)](https://github.com/systemd/systemd/blob/v257/man/systemd.link.xml), [systemd.network(5)](https://github.com/systemd/systemd/blob/v257/man/systemd.network.xml), [99-default.link](https://github.com/systemd/systemd/blob/v257/network/99-default.link), [udev-builtin-net_id.c](https://github.com/systemd/systemd/blob/v257/src/udev/udev-builtin-net_id.c), [udev-builtin-path_id.c](https://github.com/systemd/systemd/blob/v257/src/udev/udev-builtin-path_id.c), [60-autosuspend.rules](https://github.com/systemd/systemd/blob/v257/rules.d/60-autosuspend.rules), [60-autosuspend.hwdb](https://github.com/systemd/systemd/blob/v257/hwdb.d/60-autosuspend.hwdb), [issue #19406](https://github.com/systemd/systemd/issues/19406)
- Bug trackers and lists: [kernel bug 198931](https://bugzilla.kernel.org/show_bug.cgi?id=198931), [kernel bug 213685](https://bugzilla.kernel.org/show_bug.cgi?id=213685), [netdev 2026-01-27](https://lists.openwall.net/netdev/2026/01/27/232), [netdev 2025-12-21](https://lists.openwall.net/netdev/2025/12/21/39)
- Kea 3.0 ARM, [Interface Configuration](https://kea.readthedocs.io/en/kea-3.0.0/arm/dhcp4-srv.html#dhcp4-interface-configuration); [dnsmasq(8)](https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html); [nftables wiki](https://wiki.nftables.org/wiki-nftables/index.php/Matching_packet_metainformation)

Weak signals: [Banana Pi forum](https://forum.banana-pi.org/t/bpi-r2-pro-rtl8156b-usb-3-0-to-2-5gbe-sudden-loss-of-link/15511), [Framework forum](https://community.frame.work/t/tracking-framework-13-amd-supplied-realtek-usb-c-2-5gbit-nic-frequent-resets-in-left-hand-extension-slots/42160).
