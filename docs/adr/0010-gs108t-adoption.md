# Adopting a GS108T v1 that saves every change

The original Netgear GS108T has no separate save step. Power cycling keeps a partial configuration. This changes how we apply [ADR 0005](0005-adoption-confirms-itself-and-the-router-keeps-the-credentials.md) to that model. Later hardware revisions use different interfaces and are outside this driver.

## Discovery and consent

A factory GS108T v1 has SNMP off. The router checks the public login form when a device heard on a served network gives no SNMP answer. At the DHCP fallback address it uses the HAL’s per-device relay. Discovery sends no password. Firmware and settings are behind the login, so the offer is provisional. The initial offer shows **Adopt** alone. A failed job explains what went wrong and gives recovery steps for the changes already made. HTTP exposes credentials on the setup network. Use an isolated setup network. There is no certificate to pin.

## What adoption proves

The existing Adopt job signs in and checks the hardware address, model, software version, forms, VLANs, PVIDs, management mode and SNMP stations before any write. The initial version supported by the web driver is 3.0.4.7. The switch’s forwarding table supplies the missing wiring information. The router computes the port roles and checks the upstream path again. A port that needs disabling stops the job before the first change.

The switch starts in port-based mode. Changing to 802.1Q replaces the VLAN table, so the first write waits for a single factory VLAN and all eight default PVIDs. VLAN 1 must then be untagged on every port. Each new VLAN and its trunk membership must read back. The web password is limited to 15 characters. The router proves the new password by signing in again and checks the read-only SNMP station table before moving management last. The job succeeds only after the router hears the same switch on the Infrastructure VLAN, reaches its new address with the new community and checks SNMP access there. The final step verifies the saved settings. Only a successful adoption adds the password to the router’s state.

Firmware 3.0.4.7 can answer both untagged and on multiple VLANs after the management change, even after a reboot. The router checks the saved management VLAN and DHCP setting in the response to Apply, or with the same session at the new address if the response was lost. This prevents a switch still set to all VLANs from passing on a tagged reply alone. The [Debian HAL](../design/hal.md) requires a confirmed answer from the same hardware address on the matching VLAN. This establishes tagged reachability. It does not establish that the switch restricts its web interface to that VLAN.

### Amended: managed on the LAN (#257)

In the lab, moving management to the Infrastructure VLAN changed nothing on the wire. Firmware 3.0.4.7 sends DHCP and ARP and answers on the LAN untagged and on every VLAN of its uplink, whatever its management VLAN (0, 1 or 99), before a restart and after, and from its factory settings with VLAN 99 alone made. The adoption above passed only because the HAL picked its VLAN 99 entry. So it is managed on the LAN untagged (`ManagedOn::Lan`), as the Zyxel NWA is: adoption leaves its management VLAN at 0, and confirms it on the LAN, where it answers the router with the new community. It stays reachable on every VLAN of its uplink, by its firmware; its admin sign-in is kept by the password the router set. One found at its fallback address asks for no lease again by itself, so adoption restarts it through its own Device Reboot form, every change kept, and waits for it at its lease. This replaces the management move and its checks in the two paragraphs above.

Served from the Infrastructure subnet, as a trusted switch is, it answers there untagged and on VLAN 99, and the HAL reports it on VLAN 99, the VLAN whose subnet holds its address. So the router waits for a model managed on the LAN either untagged or on the Infrastructure VLAN (#358); waiting for it untagged alone timed out on every try.

Failures before a write leave the switch alone. After a write, recovery can require the front-panel **Factory Defaults** button. Neither restarting nor reverting a router revision undoes these writes. The simulator preserves changes across a power cycle so that this distinction is testable.

If a later step fails after the switch accepted the new password on sign-in, the router keeps that password for recovery. The owner can reveal or copy it through the usual admin password endpoint. Status and job updates contain no password. Since #309 it is kept in the store, written before the step that sends it, so a restart or a power cut never loses it; it is forgotten once the switch is adopted or read back at its factory settings.
