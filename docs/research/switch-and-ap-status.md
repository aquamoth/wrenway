# Status of switches and access points, and a speed test per link

Research for [issue #20](https://github.com/aquamoth/wrenway/issues/20). The question: how can the appliance show every switch and access point in the daily view as a status indicator, test each link between them so the view can point at the bad one, and show traffic over time per switch, per switch port and per device, all read-only and all offline?

In this note, **infrastructure** means the switches and access points between the appliance and the household's devices. **Client** means anything attached to a switch port or an access point. Sources are listed at the end and cited inline as [S1], [S2] and so on. Anything I could not confirm against a primary source is marked **[unverified]**.

## Summary

- **Standards do most of the work, if the equipment speaks SNMP.** Any switch with an SNMP agent exposes port state, negotiated speed, error counters and 64-bit traffic counters through IF-MIB, the MAC-to-port table through BRIDGE-MIB or Q-BRIDGE-MIB, and its LLDP neighbours through LLDP-MIB. Zyxel GS1900 and XMG1915, Netgear GS108Tv3, TP-Link Omada switches, MikroTik RouterOS and SwOS, and UniFi switches all have an SNMP agent, usually off by default. Reading it is not managing the switch.
- **Topology comes from LLDP plus MAC tables.** LLDP tells each managed switch who sits on each port. The forwarding table tells which client MACs were seen on each port. Together they give the tree. MikroTik SwOS has no LLDP, only MNDP. Unmanaged switches are invisible and can only be inferred.
- **Access points split three ways.** OpenWrt exposes everything locally: per-client signal, PHY rate and byte counters through hostapd on ubus, reachable as JSON-RPC over HTTP. UniFi and Omada access points report through their own controller, which can run locally. Zyxel's small-business access points, the NWA50AX Pro among them, have no SNMP and no local API in stock firmware. The NWA50AX Pro runs OpenWrt since 23.05.
- **A switch can't be a speed-test endpoint.** Active throughput tests need iperf3 (or MikroTik's bandwidth test) on the far end. In practice that means OpenWrt access points and the appliance itself. Each hop's health is read passively instead: negotiated speed, duplex, error and discard counters, and utilisation. A combination of short iperf3 runs to each OpenWrt AP and per-port counters along the path is enough to point at one link in most cases.
- **Everything above works offline** except the cloud-managed modes: Zyxel Nebula, NETGEAR Insight, Omada's cloud-based controller and UniFi's hosted control plane. All of those have a local alternative.

## 1. Discovery and topology

### LLDP and LLDP-MED

LLDP (IEEE 802.1AB) has each port send a small frame at a fixed interval to its direct neighbour, carrying chassis ID, port ID, port description, system name, system description, capabilities (bridge, router, WLAN access point) and a management address. The MIB defaults are a 30-second transmit interval and a hold multiplier of 4, which gives a 120-second time-to-live [S1]. A switch stores what it hears in `lldpRemTable`, indexed by local port number, with columns `lldpRemChassisId`, `lldpRemPortId`, `lldpRemPortDesc`, `lldpRemSysName`, `lldpRemSysDesc` and `lldpRemSysCapEnabled`. It stores neighbours' management addresses in `lldpRemManAddrTable` [S1]. Polling `lldpRemTable` on every managed switch over SNMP gives the switch-to-switch and switch-to-AP edges of the tree.

LLDP-MED (ANSI/TIA-1057) adds endpoint TLVs: device class, network policy, inventory (model, firmware, serial) and extended power-via-MDI (requested and allocated PoE power) [S2][S11].

On the appliance itself, **lldpd** is the natural agent. It speaks LLDP, CDP, EDP, SONMP and FDP, picks the right one per interface, decodes LLDP-MED, and exposes neighbours through `lldpcli -f json` and an SNMP subagent [S2][S3]. It is already an OpenWrt core package, so OpenWrt access points can run it too [S16].

Support among the families in scope:

| Family | LLDP | LLDP-MED | Default |
|---|---|---|---|
| Zyxel GS1900 | yes | [unverified] | configurable global state [S20] |
| Zyxel XMG1915 | yes | yes | [unverified] [S21][S22] |
| Netgear GS108Tv3 | yes | yes | [unverified] [S24] |
| TP-Link Omada / JetStream switches | yes | yes | LLDP disabled by default on T-series [S25][S27] |
| MikroTik RouterOS | yes, plus CDP and MNDP | yes (property added in 7.23) | all three on [S30][S31] |
| MikroTik SwOS (CSS series) | **no** ("LLDP is not supported") | no | MNDP only [S33] |
| OpenWrt | via lldpd | via lldpd | package must be installed [S16] |
| Zyxel NWA50AX Pro (stock) | not documented | — | — [S23] |

### CDP and MNDP

CDP is Cisco's own protocol and matters only if Cisco gear turns up. lldpd receives it [S2]. MNDP is MikroTik's own broadcast protocol on UDP port 5678 [S32]. RouterOS sends it every 30 seconds by default [S31], and SwOS uses it instead of LLDP [S33]. lldpd does not speak MNDP, so a small UDP listener is needed to see SwOS switches by protocol. RouterOS's own `lldpRemTable` holds only LLDP neighbours. Entries learned only by CDP or MNDP are not exposed in LLDP-MIB [S31].

### Forwarding tables: which client is on which port

A switch learns which source MACs arrive on which port. BRIDGE-MIB's `dot1dTpFdbTable` lists `(MAC, bridge port)` and `dot1dBasePortIfIndex` maps a bridge port number to the IF-MIB `ifIndex` [S5]. On VLAN-aware switches, Q-BRIDGE-MIB's `dot1qTpFdbTable` is indexed by `(dot1qFdbId, MAC)`, with `dot1qTpFdbPort` and a status of `learned(3)`, `self(4)`, `mgmt(5)` and so on [S6]. Only `learned` entries are clients. Entries age out after the bridge aging time, which 802.1D recommends at 300 seconds [S5]. A client that has been silent for five minutes therefore drops out of the table, so poll the table regularly and keep the last-seen port.

To place every client: take the client's MAC from the appliance's own DHCP leases and ARP/neighbour table, then find the switch port where it was `learned`. A MAC is seen on every port along the path, so the right port is the one that is not an uplink. Uplinks are the ports with an LLDP neighbour, or the ports towards the appliance. Wi-Fi clients show up on the AP's uplink port, and the AP's station list separates them.

Support: the TP-Link JetStream/Omada datasheet lists Bridge MIB (RFC 1493) and P/Q-Bridge MIB (RFC 2674) [S26]. The XMG1915 datasheet lists RFC 1493 and RFC 2674 [S22]. MikroTik RouterOS lists BRIDGE-MIB [S29] and SwOS lists BRIDGE-MIB [S33]. Netgear GS108Tv3 shows a "supported MIBs" page on the switch, and its manual does not print the list [S24]. Zyxel GS1900 exposes a MAC table in the UI [S20], and whether that table is readable through BRIDGE-MIB is **[unverified]**.

### DHCP, ARP and mDNS

The appliance runs DHCP and sees every ARP/neighbour entry. That is enough to list the IPs of infrastructure that takes a DHCP address, and the MAC's OUI hints at the vendor. It tells nothing about topology. Vendor discovery protocols such as UniFi's on UDP 10001 [S36] help to find equipment, and none of them is needed when LLDP and SNMP are on.

mDNS (RFC 6762) works only on the local link [S8]. Hardly any switch or AP in this class advertises itself on mDNS **[unverified]**. It is not a discovery path for infrastructure. It stays useful for naming household devices.

### Unmanaged switches: inference only

An unmanaged switch has no agent, no counters to read and no LLDP of its own. What the appliance can infer:

- A managed port, or an appliance port, with several `learned` MACs and no LLDP neighbour has *something* switching behind it: an unmanaged switch, or an access point that doesn't send LLDP.
- The managed side of that link still reports negotiated speed, errors and traffic, so the link *into* the unmanaged switch is visible. Its other ports are not.
- LLDP frames go to a MAC address that standard bridges must not forward. Cheap unmanaged switches often forward them anyway, so a managed port may list several LLDP neighbours at once. That points to an unmanaged switch in between **[unverified]**.

The UI can draw such a switch as an "unmanaged segment" with the clients behind it, never with its own status.

## 2. Status that can be read without managing

### Switches (IF-MIB, EtherLike-MIB, POWER-ETHERNET-MIB)

- **Up or down:** ICMP reachability of the management address, plus `sysUpTime`. A drop in uptime means a reboot. IF-MIB's `ifCounterDiscontinuityTime` records when counters were reset [S4].
- **Port link state:** `ifOperStatus` (up, down, testing, …), read next to `ifAdminStatus`. An admin-down port is down by intent, not a fault [S4].
- **Negotiated speed:** `ifHighSpeed`, in Mb/s [S4]. A gigabit-capable port linked at 100 is the classic sign of a damaged cable or a bad pair.
- **Duplex:** `dot3StatsDuplexStatus` (unknown, half, full) [S7]. Half duplex on a modern link means a negotiation fault.
- **Errors:** `ifInErrors` and `ifOutErrors`, `ifInDiscards` and `ifOutDiscards` [S4], and in finer detail `dot3StatsFCSErrors`, `dot3StatsAlignmentErrors`, `dot3StatsSymbolErrors` and the late or excessive collision counters [S7]. FCS and symbol errors that keep rising point at the physical link. Discards point at congestion.
- **PoE:** POWER-ETHERNET-MIB gives per-port `pethPsePortDetectionStatus` (disabled, searching, deliveringPower, fault, …) and the power class of the attached device. Consumption in watts is reported only for the whole PSE (`pethMainPseConsumptionPower`), not per port [S9]. Per-port watts need a vendor MIB, LLDP-MED power TLVs, or the vendor's UI. The XMG1915 datasheet lists RFC 3621 [S22], and MikroTik's private MIB covers PoE-out on SwOS [S33]. The rest is **[unverified]**.
- **Identity:** `sysDescr`, `sysName` and `sysObjectID` from MIB-II, plus ENTITY-MIB where present for model and firmware [S10].

Many smart switches also have a cable diagnostic (TDR) in the web UI: GS1900 [S20], GS108Tv3 [S24], Omada switches [S26]. It is triggered by hand, and it can bring the port down while it runs **[unverified]**, so it belongs in the switch's own UI, not in wrenway.

Support gap to plan for: the datasheets cite RFC 1213 (MIB-II), not RFC 2863 (IF-MIB) [S22][S26]. MIB-II has only 32-bit counters and no `ifHighSpeed`. Whether a given switch has `ifHCInOctets` and `ifHighSpeed` is **[unverified]** until probed. Wrenway should probe each switch once and fall back to 32-bit counters (see section 3).

### Access points

What a status indicator wants from an AP: reachable, uplink speed, clients per radio, and per-client signal and rate.

- **OpenWrt.** hostapd registers a ubus object per BSS (`hostapd.<ifname>`). Its `get_clients` method returns, per station, flags (auth, assoc, authorized…), `bytes` {rx, tx} (64-bit), `packets`, `airtime`, `rate` {rx, tx} in kbit/s, and `signal` in dBm [S12]. `get_status` adds channel, frequency and channel busy time [S12]. hostapd also emits ubus notifications on auth and assoc requests [S12]. rpcd's `iwinfo` object gives the same per radio: `info`, `assoclist` (signal, inactive time, connected time, rx/tx bytes), `survey` and `scan` [S13]. netifd's `network.device status` reports per-port counters (rx_bytes, tx_errors…) and link state for the wired uplink [S15]. All of it is reachable remotely as JSON-RPC 2.0 over HTTP at `/ubus` through uhttpd, after a `session login`, and ACLs restrict a user to read-only methods [S14][S13]. uhttpd can also stream ubus events as server-sent events at `/ubus/subscribe/` [S14]. An OpenWrt AP can run `net-snmp`, `lldpd` and `iperf3` as packages, and `prometheus-node-exporter-lua` with its `hostapd_stations` and `wifi_stations` collectors [S16].
- **Zyxel NWA50AX Pro, stock firmware.** It runs standalone (web UI and CLI) or under Nebula, which is cloud-only. Zyxel's spec sheet says "SNMP: NO" [S23], and Zyxel staff confirmed in 2024 that the small-business models have no SNMP [S23b]. The standalone web UI shows a station list with RSSI, Rx and Tx rate and association time [S23c], but there is no documented API to read it. The appliance can only ping the AP and see its uplink port on the switch. **The NWA50AX Pro is supported by OpenWrt** (MediaTek MT7981, 512 MB RAM, 256 MB NAND, one 2.5 GbE port), added in July 2023 and shipped since OpenWrt 23.05.0. It installs from the vendor web UI as a factory image, with a dual-image caveat: OpenWrt must land in slot A [S17].
- **UniFi.** Access points report to the UniFi Network application, which runs on a local console, a CloudKey or a self-hosted UniFi OS Server. Ubiquiti describes the control plane as local, with the cloud only brokering remote access [S36]. SNMP on UniFi devices needs them adopted by UniFi Network, and is switched on centrally (v1/v2c or v3, no traps yet) [S34]. The local Network API ("Integrations", API key) covers devices, client activity and traffic [S35][S37]. The exact endpoints and counter fields are **[unverified]**: the docs are rendered client-side and I could not read them. USW Flex and Ultra switches have no SNMP [S34].
- **TP-Link Omada.** EAPs run standalone (web UI or app) or under a controller: a software controller, an OC200/OC300 hardware controller, or the cloud-based one [S28][S28b]. A controller-managed EAP's own web page goes away **[unverified]**. The controller exposes an Open API (OAuth client-credentials, configured under Global View > Settings > Platform Integration) on hardware, software and cloud controllers alike [S28c]. A local software or hardware controller is the offline path. Whether its first setup needs a TP-Link cloud account is **[unverified]**.
- **MikroTik RouterOS APs.** The REST API (RouterOS 7.1+, HTTPS, basic auth, `/rest/…`) exposes anything the console shows, including the wireless registration table and interface counters. Commands time out at 60 seconds [S30b]. SNMP gives IF-MIB [S29].

## 3. Traffic counters over time

### Switch ports: IF-MIB 64-bit counters

RFC 2863 requires 64-bit octet counters (`ifHCInOctets`, `ifHCOutOctets`) on any interface faster than 20 Mb/s, and 64-bit packet counters too at 650 Mb/s and faster [S4]. The reason is wrap time: a 32-bit octet counter wraps in about 34 seconds at 1 Gb/s [S4], about 14 seconds at 2.5 Gb/s and about 3.4 seconds at 10 Gb/s (2³² bytes divided by the line rate). A 64-bit counter takes years to wrap even at 1 Tb/s [S4].

Sensible poll rates:

- **History** (graphs per switch and per port): every 60 seconds with 64-bit counters. Store deltas and roll them up into coarser buckets over time. Use `ifCounterDiscontinuityTime` or `sysUpTime` to discard the bogus delta after a reboot [S4].
- **Live view** (while someone has the screen open): every 5–10 seconds on the ports shown.
- **32-bit-only switches:** poll faster than the wrap time at the port's speed (under 30 seconds on gigabit), or show only coarse rates. A sample where the counter went backwards is ambiguous and must be dropped.
- **Topology and inventory:** LLDP and forwarding tables every 1–5 minutes. The 300-second FDB aging [S5] and the 120-second LLDP TTL [S1] set the useful range.

Embedded SNMP agents on cheap switches run on small CPUs. Bulk-walk only the columns you need (`GetBulk`), and avoid walking the whole tree on every cycle **[unverified as a measured limit; general practice]**.

### Per device

- **Internet traffic per device** is best counted on the appliance, which routes it, with firewall or conntrack counters. That needs nothing from the switches.
- **LAN traffic per device** is visible only where the device is the only thing on a switch port. That port's counters *are* the device's counters. Behind an unmanaged switch or an AP, the port aggregates many devices.
- **Wi-Fi clients:** OpenWrt's per-station `bytes` {rx, tx} from hostapd or iwinfo [S12][S13] give per-device traffic, polled every 10–30 seconds. These counters restart when a client reassociates. UniFi and Omada give per-client usage through their controllers [S35][S28c].

### sFlow, NetFlow, IPFIX

sFlow v5 carries two things: sampled packet headers (1 in N) and periodic counter samples. The counter sample is essentially the IF-MIB counters with 64-bit octets, pushed over UDP port 6343 [S18]. The spec cites typical counter polling intervals of 20–120 seconds [S18]. In this niche, sFlow appears on TP-Link's L2+ T2600G line [S27b]. I found no sFlow in the GS1900, XMG1915 or GS108Tv3 manuals [S20][S21][S24]. It adds little over SNMP polling for counters. Sampled flows would show *what* traffic crosses a port, at the cost of a collector.

NetFlow v9 (RFC 3954) and IPFIX (RFC 7011) are flow export from routers. MikroTik RouterOS exports NetFlow v1/v5/v9 and IPFIX, but only for traffic the CPU handles. Hardware-offloaded bridged traffic is invisible to it [S30c]. Smart switches in this class do not export flows **[unverified for each model]**. The appliance is the place to collect flows for routed traffic, if wrenway ever wants them.

## 4. Per-link speed and health

### What can be measured actively

Throughput is measured between two endpoints, so it covers every link *and* both endpoints' CPUs on the path. iperf3 is the standard tool [S19]:

- Default test length is 10 seconds (`-t`). `-R` reverses the direction, `--bidir` runs both at once, and `-P` sets parallel streams. Since 3.16 each stream gets its own thread, which lifts the old one-core limit [S19][S19b].
- UDP mode defaults to 1 Mb/s (`-b`), so a UDP test at a capped rate can check loss and jitter without saturating the link [S19].
- A server runs one test at a time. A second client gets "the server is busy running a test" [S19c]. `-1` (`--one-off`) makes the server exit after one test [S19]. Optional RSA-based user authentication exists [S19].
- OpenWrt ships iperf3 (3.22 in the current packages feed) [S16].

Endpoints in practice:

- **The appliance** (x86), always.
- **OpenWrt access points.** Start `iperf3 -s -1` on demand over SSH or ubus instead of leaving a listener open.
- **MikroTik RouterOS** has its own Bandwidth Test server, on by default, which is not iperf-compatible **[unverified]**. MikroTik warns that it uses all available bandwidth and a lot of CPU. Their advice for measuring a router's throughput is to test *through* it, not to it [S30d].
- **Switches can't host an endpoint.** Smart switches have no iperf, and their management CPU would cap the result anyway.
- **UniFi, Omada and stock Zyxel APs** have no documented iperf endpoint **[unverified]**.

An AP-class CPU (for example the MT7981's two cores) may not fill a 2.5 GbE link with TCP. A result far below the negotiated speed is then ambiguous **[unverified for specific models]**. Read active results next to the passive data below.

### Passive alternatives, per hop

For every hop that has a managed switch on at least one end:

1. **Negotiated speed and duplex** (`ifHighSpeed`, `dot3StatsDuplexStatus`). 100 Mb/s or half duplex on a gigabit link is a near-certain fault [S4][S7].
2. **Error counters** (`ifInErrors`, FCS, symbol errors) that rise over time point at a bad cable, connector or port [S4][S7].
3. **Discards and utilisation:** a port near line rate, or with rising output discards, is congested, not broken [S4].
4. **For Wi-Fi hops**, the AP's view of the client: signal, PHY rate, airtime [S12]. For a wireless mesh uplink, the same numbers on the uplink station.

These cost nothing, run all the time, and point at one physical link, because each counter belongs to one port.

### Pointing at the bad link

With a path appliance → switch A → switch B → AP2, and AP1 on switch A:

- iperf3 appliance↔AP1 is good and appliance↔AP2 is bad: the fault is A→B, B→AP2, or AP2 itself.
- iperf3 AP1↔AP2 between two OpenWrt APs separates out the appliance's own link.
- The port counters on A and B for those ports usually settle which one: lower negotiated speed, rising errors, or saturation.
- Reading the switch counters on the path *during* an iperf3 run confirms that the test traffic crossed the expected ports.

### How disruptive active tests are

A TCP iperf3 test fills the narrowest link on the path for its whole duration. That is the point of the test, and it also means the household's traffic on that path queues behind it. On Wi-Fi it takes airtime from every other client of that AP. Keep tests:

- **owner-triggered or rare**, never on a tight schedule;
- **short** (3–5 seconds, not the default 10);
- **one at a time**, which the iperf3 server enforces anyway [S19c];
- **capped UDP** (`-b`) when the goal is loss or jitter, not peak throughput.

Passive counters cost a few SNMP or ubus requests a minute and disturb nothing.

## 5. Vendor families: what each exposes locally

| Family | Local read path | Topology | Traffic | Speed-test endpoint | Needs controller or cloud? |
|---|---|---|---|---|---|
| Zyxel GS1900 | SNMP v1/v2c/v3 [S20] | LLDP, MAC table [S20] | port counters (interface, Ethernet-like and RMON MIB counters in UI) [S20] | no | no (standalone web UI) |
| Zyxel XMG1915 | SNMP v1/v2c/v3, RMON [S22] | LLDP, LLDP-MED, Bridge and Q-Bridge MIBs [S22] | port counters, RFC 3621 PoE [S22] | no | no in standalone mode. Nebula mode is cloud-managed [S21] |
| Zyxel NWA50AX Pro, stock | none (no SNMP [S23]) | — | web UI only [S23c] | no | standalone or Nebula (cloud) [S23] |
| Zyxel NWA50AX Pro, OpenWrt | ubus/rpcd over HTTP, optional SNMP [S12–S17] | lldpd | per-client bytes, signal, rate [S12] | **yes**, iperf3 [S16] | no |
| Netgear GS108Tv3 class | SNMP v1/v2c and v3 (one admin user, DES privacy) [S24] | LLDP, LLDP-MED, MAC table [S24] | port statistics [S24] | no | no. Insight cloud is optional and paid [S24] |
| TP-Link Omada / JetStream switches | SNMP v1/v2c/v3, RMON, MIB-II, Bridge, P/Q-Bridge MIBs [S26]. SNMP also settable from the controller [S28d] | LLDP, LLDP-MED (off by default on T-series [S25]) | port counters. sFlow on T2600G only [S27b] | no | no for switches standalone. A local controller for the Open API |
| TP-Link Omada EAPs | standalone web UI. Open API via the controller [S28c] | controller | per-client via the controller | no **[unverified]** | a local software or hardware controller works. Cloud is optional |
| Ubiquiti UniFi | SNMP and the local Network API, both through UniFi Network [S34][S35] | via controller. LLDP **[unverified]** | per-device and per-client via the API [S35] | no **[unverified]** | needs UniFi Network (local console or self-hosted) [S36]. Hosted is optional |
| MikroTik RouterOS (CRS, hAP, cAP…) | SNMP (off by default) [S29], REST API (7.1+) [S30b] | LLDP, LLDP-MED, CDP, MNDP [S30][S31] | IF-MIB. NetFlow/IPFIX for CPU traffic [S30c] | Bandwidth Test (proprietary) [S30d] | no |
| MikroTik SwOS (CSS) | SNMP v1/v2c read-only. IF-MIB, BRIDGE-MIB, MIKROTIK-MIB [S33] | MNDP only, **no LLDP** [S33] | IF-MIB, host table [S33] | no | no |
| Any OpenWrt AP | ubus/rpcd JSON-RPC, optional SNMP, lldpd, node-exporter [S12–S16] | lldpd | per-client bytes, signal, rate. Per-port counters [S12][S15] | **yes**, iperf3 | no |

Netgear's "Plus" web-managed switches (GS105E/GS108E class) and Zyxel's GS1200 line are a step below "smart". They have no SNMP and use a proprietary discovery and configuration protocol, so for wrenway they behave like unmanaged switches **[unverified]**.

## 6. What this means for wrenway

**Discovery.** Run lldpd on the appliance for its direct neighbours, plus a small MNDP listener for MikroTik SwOS. Then walk outwards: for each infrastructure address the owner confirms, read SNMP `sysDescr`, `lldpRemTable` and the forwarding table, and follow LLDP neighbours to the next switch. Join forwarding-table MACs with the appliance's DHCP and ARP data to place each client on a port. Draw ports with several MACs and no LLDP neighbour as an unmanaged segment. Vendor controllers (UniFi Network, Omada controller) are optional sources the owner can point wrenway at. They are never required, and the cloud paths are never used.

**Status.** Poll IF-MIB per switch: `ifOperStatus`, `ifHighSpeed`, errors and discards, plus `dot3StatsDuplexStatus` and PoE status where present. Poll OpenWrt APs through ubus: `hostapd.*` `get_clients` and `get_status`, and `network.device status`. Ping everything for up or down. Probe each switch once for 64-bit counters, `ifHighSpeed` and Q-BRIDGE support, and keep a per-switch capability record behind the platform adapter, so the UI knows what to show.

**Counters.** 64-bit port counters every 60 seconds for history, 5–10 seconds while a live view is open, and per-client Wi-Fi bytes every 10–30 seconds. Per-device internet traffic comes from the appliance itself. Skip sFlow and NetFlow for a first version, because SNMP counters cover the ask.

**Per-link tests.** Passive health on every hop, all the time. Active iperf3 tests only between the appliance and OpenWrt APs (and AP↔AP). Owner-triggered, short, one at a time, with an on-demand one-off server on the AP. The result is read next to the switch counters on the path, so the UI can name the hop.

**What the UI can promise, per hardware class:**

- **Router only (small install):** appliance link state, speed and traffic, and per-device internet traffic. Nothing else to show.
- **Unmanaged switch:** never a status indicator of its own. The UI can show the link *into* it, if that link starts on a managed port or the appliance, and the clients seen behind it.
- **Managed switch with SNMP turned on:** up or down, every port's link, speed, errors and traffic over time, and the clients per port. No speed test *to* it, only health of its links.
- **MikroTik SwOS:** as a managed switch, except topology comes from MNDP and forwarding tables, without LLDP.
- **OpenWrt access point:** the full set. Up or down, uplink speed and errors, clients per radio with signal and rate, per-client traffic, and an active speed test.
- **UniFi or Omada access point:** status, clients and traffic only if the owner runs the vendor's local controller and gives wrenway a read-only API key. No speed test.
- **Zyxel NWA50AX Pro on stock firmware, or any AP without SNMP or an API:** only reachable or unreachable, plus its uplink port's state if a managed switch feeds it. The honest suggestion to the owner is to flash OpenWrt, which this model supports.

The SNMP agent, LLDP and an OpenWrt package or two each need a one-time switch-on by the owner on each switch or AP. Wrenway can explain that step and must not perform it, because managing infrastructure is out of scope.

## Sources

Standards and specifications

- [S1] IEEE 802.1, LLDP-MIB (2005-05-06): `lldpMessageTxInterval` default 30, `lldpMessageTxHoldMultiplier` default 4, `lldpRemTable`, `lldpRemManAddrTable`. <http://ieee802.org/1/files/public/MIBs/LLDP-MIB-200505060000Z.mib>
- [S4] RFC 2863, The Interfaces Group MIB (ifOperStatus, ifHighSpeed, ifHC* counters, section 3.1.6 on counter sizes and wrap times). <https://www.rfc-editor.org/rfc/rfc2863>
- [S5] RFC 4188, Definitions of Managed Objects for Bridges (dot1dTpFdbTable, dot1dBasePortIfIndex, dot1dTpAgingTime default 300 s). <https://www.rfc-editor.org/rfc/rfc4188>
- [S6] RFC 4363, Q-BRIDGE-MIB (dot1qTpFdbTable, dot1qTpFdbPort, dot1qTpFdbStatus). <https://www.rfc-editor.org/rfc/rfc4363>
- [S7] RFC 3635, Ethernet-like Interface Types MIB (dot3StatsTable, dot3StatsDuplexStatus). <https://www.rfc-editor.org/rfc/rfc3635>
- [S8] RFC 6762, Multicast DNS. <https://www.rfc-editor.org/rfc/rfc6762>
- [S9] RFC 3621, Power Ethernet MIB. <https://www.rfc-editor.org/rfc/rfc3621>
- [S10] RFC 4133, Entity MIB. <https://www.rfc-editor.org/rfc/rfc4133>
- [S18] sFlow Version 5 specification (counter samples, `if_counters`, UDP 6343, typical polling 20–120 s). <https://sflow.org/sflow_version_5.txt>
- RFC 3954, NetFlow v9. <https://www.rfc-editor.org/rfc/rfc3954>. RFC 7011, IPFIX. <https://www.rfc-editor.org/rfc/rfc7011>

Projects

- [S2] lldpd features (protocols, LLDP-MED, SNMP subagent). <https://lldpd.github.io/features.html>
- [S3] lldpd usage (`lldpcli -f json`). <https://lldpd.github.io/usage.html>
- [S11] LLDP-MED TLVs as listed by lldpd [S2] and MikroTik [S30]. The ANSI/TIA-1057 text itself was not consulted.
- [S12] OpenWrt hostapd ubus integration, `package/network/services/hostapd/src/src/ap/ubus.c` (`get_clients`, `get_status`, notifications). <https://github.com/openwrt/openwrt/blob/main/package/network/services/hostapd/src/src/ap/ubus.c>
- [S13] OpenWrt rpcd, `iwinfo.c` (`assoclist`, `info`, `survey`) and `session.c` (`login`, ACLs). <https://github.com/openwrt/rpcd>
- [S14] OpenWrt uhttpd, `ubus.c` (JSON-RPC 2.0 at `/ubus`, `/ubus/subscribe/` event stream). <https://github.com/openwrt/uhttpd/blob/master/ubus.c>
- [S15] OpenWrt netifd, `system-linux.c` (device statistics in `network.device status`). <https://github.com/openwrt/netifd>
- [S16] OpenWrt packages: `lldpd` (core, `package/network/services/lldpd`), and in the packages feed `net/iperf3` (3.22), `net/net-snmp`, `net/softflowd`, `utils/prometheus-node-exporter-lua` (collectors `hostapd_stations`, `wifi_stations`). <https://github.com/openwrt/openwrt>, <https://github.com/openwrt/packages>
- [S17] OpenWrt commit "mediatek: add support for ZyXEL NWA50AX Pro" (f0445746f6, 2023-07-15; hardware and install notes). Device present in `target/linux/mediatek/image/filogic.mk` at tag v23.05.0. <https://github.com/openwrt/openwrt/commit/f0445746f6fd96fc7c5394b238153bd2ff22bc5b>. The OpenWrt wiki's device page was behind a bot wall and not read.
- [S19] iperf3, Invoking iperf3. <https://software.es.net/iperf/invoking.html>. [S19b] iperf3 FAQ (multithreading from 3.16). <https://software.es.net/iperf/faq.html>. [S19c] iperf3 source, `src/iperf_error.c` ("the server is busy running a test"). <https://github.com/esnet/iperf>

Vendors

- [S20] Zyxel, GS1900 Series User's Guide V2.80 Ed1 (SNMP v1/v2c/v3, LLDP, MAC table, port counters, cable diagnostics). <https://download.zyxel.com/GS1900-48HPv2/user_guide/GS1900-48HPv2_V2.80_Ed1.pdf>
- [S21] Zyxel, XMG1915 Series User's Guide V4.80 Ed1 (SNMP, LLDP, LLDP-MED, MAC table, NebulaFlex standalone and cloud modes). <https://download.zyxel.com/XMG1915-10E/user_guide/XMG1915-10E_V4.80_Ed1.pdf>
- [S22] Zyxel, XMG1915 Series datasheet (SNMP v1/v2c/v3, RMON, LLDP and LLDP-MED, MIB list including RFC 1493, 2674, 3621). <https://static.us.zyxel.com/pdf/2024/switch/ds_XMG1915-10EP.pdf>
- [S23] Zyxel, NWA50AX PRO specifications ("SNMP: NO", operating modes standalone and Nebula, 1 × 2.5 GbE). <https://www.zyxel.com/global/en/products/wireless/nwa50ax-pro/specifications>. [S23b] Zyxel Community, staff reply, May 2024. <https://community.zyxel.com/en/discussion/22632/nwa50ax-pro-no-snmp-referral-into-configuration-section-nor-manual>. [S23c] Zyxel, NWA30/50/55/90 Series User's Guide V7.12–7.40 (Station List). <https://download.zyxel.com/NWA50AX_PRO/user_guide/NWA50AX%20PRO-UG.pdf>
- [S24] NETGEAR, GS108Tv3/GS110TPv3/GS110TPP User Manual, 202-11992-05, May 2021 (SNMPv1/v2, SNMPv3 single admin user with MD5/SHA and DES, LLDP, LLDP-MED, MAC table, port statistics, cable test, Insight optional). NETGEAR's download server refused automated access, so this was read from a retailer-hosted copy of the same document.
- [S25] TP-Link, Configuring LLDP (T-series, default disabled). <https://www.tp-link.com/us/configuration-guides/configuring_lldp/?configurationId=18043>
- [S26] TP-Link, JetStream TL-SG2008 V3 / TL-SG2008P / TL-SG2210P datasheet (Omada SDN, SNMP v1/v2c/v3, RMON, MIB list, cable diagnostics). <https://static.tp-link.com/upload/product-overview/2023/202311/20231109/TL-SG2008P(UN)_V1_Datasheet.pdf>
- [S27b] TP-Link, Configuring sFlow (T2600G models). <https://www.tp-link.com/us/configuration-guides/configuring_sflow/?configurationId=18211>
- [S28] Omada, Getting started without an Omada Controller. <https://support.omadanetworks.com/us/document/13221/>. [S28b] Omada, How to set up an Omada EAP in standalone mode. <https://support.omadanetworks.com/us/document/112424/>. [S28c] Omada, How to create a site via Open API (Platform Integration, client-credentials mode, hardware, software and cloud controllers). <https://support.omadanetworks.com/sg/document/109315/>. [S28d] Omada, Features available when a switch is managed by the controller (SNMP, LLDP-MED). <https://support.omadanetworks.com/us/document/13032/>
- [S29] MikroTik, RouterOS SNMP (MIB list, disabled by default). <https://help.mikrotik.com/docs/spaces/ROS/pages/8978519/SNMP>
- [S30] MikroTik, RouterOS Neighbor discovery (CDP, LLDP, MNDP on by default, `lldp-med` from 7.23). <https://help.mikrotik.com/docs/spaces/ROS/pages/24805517/Neighbor+discovery>. [S30b] REST API (7.1beta4+, `/rest`, 60 s timeout). <https://help.mikrotik.com/docs/spaces/ROS/pages/47579162/REST+API>. [S30c] Traffic Flow (NetFlow v1/v5/v9, IPFIX, CPU traffic only). <https://help.mikrotik.com/docs/spaces/ROS/pages/21102653/Traffic+Flow>. [S30d] Bandwidth Test. <https://help.mikrotik.com/docs/spaces/ROS/pages/7962644/Bandwidth+Test>
- [S31] MikroTik, Neighbor Discovery, new manual (30 s interval, LLDP-MIB holds LLDP neighbours only, LLDP-MED). <https://manual.mikrotik.com/docs/system-information-and-utilities/neighbor-discovery/>
- [S32] MikroTik, RouterOS v2.6 manual, MNDP (UDP 5678). <https://mikrotik.com/documentation/manual_2.6/IP/MNDP.html>
- [S33] MikroTik, SwOS CSS610 series manual ("LLDP is not supported", MNDP, SNMP v1/v2c, IF-MIB, BRIDGE-MIB, MIKROTIK-MIB, host table). <https://help.mikrotik.com/docs/spaces/SWOS/pages/76939305/CSS610+series+Manual>
- [S34] Ubiquiti, SNMP Monitoring in UniFi Network (requires adopted devices; USW Flex and Ultra unsupported; no traps). <https://help.ui.com/hc/en-us/articles/33502980942615-SNMP-Monitoring-in-UniFi-Network>
- [S35] Ubiquiti, Getting Started with the Official UniFi API (local Network API under Integrations: devices, clients, traffic). <https://help.ui.com/hc/en-us/articles/30076656117655-Getting-Started-with-the-Official-UniFi-API>
- [S36] Ubiquiti, UniFi Device Adoption (TCP 8080, UDP 10001). <https://help.ui.com/hc/en-us/articles/360012622613-UniFi-Device-Adoption>. Understanding UniFi Cloud Architecture (local control plane, self-hosted UniFi OS Server). <https://help.ui.com/hc/en-us/articles/30319146145175-Understanding-UniFi-Cloud-Architecture>
- [S37] Ubiquiti developer portal, Network API getting started (local endpoints per site, API keys). <https://developer.ui.com/network/v10.1.84/gettingstarted>
