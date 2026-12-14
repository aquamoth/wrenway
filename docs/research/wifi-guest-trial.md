# A Debian station joined an OpenWrt access point across two VMs

[Can a Debian station join an OpenWrt access point across two lab VMs?](https://github.com/aquamoth/wrenway/issues/235) followed [Research: simulated Wi-Fi clients and two access points in the lab](https://github.com/aquamoth/wrenway/issues/234).

**Use simulated association for the hands-on lab.** An isolated two-guest experiment passed. Both radio drivers ran inside guests. The host needed no radio module, privileged networking or change to its network. The test did not use a Wrenway router or an existing lab.

## Repeating the experiment

- Boot two independent x86-64 QEMU/KVM guests. Connect a pair of virtio Ethernet interfaces by a QEMU stream over a private Unix socket. Give these interfaces a dedicated static /30 with no gateway. The station has no other Ethernet interface. Keep the OpenWrt LAN and WAN sockets disconnected. Place the relay on a third interface outside both. Leave out QEMU user networking.
- Build [vwifi at c3822ba](https://github.com/Raizo62/vwifi/tree/c3822baaae468b7d5c50be78431f9ad8ec49cbeb) in Debian 13 with CMake, GCC, pkg-config, libnl-3-dev and libnl-genl-3-dev. Disable vhost. Link statically, including both libnl archives. The same client executable ran in Debian and OpenWrt. CMake selected shared libnl by default, so the experiment selected the two static archives explicitly at link time.
- The station ran Debian 13 with kernel 6.12.121, iw, wpasupplicant and BusyBox udhcpc. Run vwifi-server in this guest, then vwifi-client against loopback. The OpenWrt client connects to that server over the private link. Both use TCP. Start mac80211_hwsim with zero radios in each guest and request one radio with a distinct locally administered address per client.
- Use the lab's pinned OpenWrt 25.12.6 generic x86-64 ImageBuilder with kmod-mac80211-hwsim, wpad-openssl, hostapd-utils and iw-full. Leave out conflicting basic wpad and iw variants. This test used kernel 6.12.112. OpenWrt auto-loaded two radios despite the kernel argument. Unload the guest module and use `insmod mac80211_hwsim radios=0` before starting the relay client, or set the module option in the guest image. Verify the count. Create the wireless configuration after the radio exists.
- For this simulated radio, select 2.4 GHz, HT20, channel 1, WPA2-PSK and the LAN bridge. The generated 6 GHz defaults and the pseudo-country code 00 were unsuitable. Hostapd rejected 00 with 802.11d enabled. Use a valid test regulatory configuration in the virtual fixture. This establishes no production regulatory policy.
- Wait for AP-ENABLED, scan from the station, then use wpa_supplicant on the wireless interface. Wait for actual state rather than a fixed delay. Run DHCP on that interface, apply its lease and check the route to the LAN gateway.

## Observations

| Check | Result |
| --- | --- |
| Scan | The test network appeared on the expected channel with PSK authentication. |
| Wrong password | The four-way handshake failed with WRONG_KEY. OpenWrt reported the station unauthorized. Association alone was insufficient. |
| Correct password | The station reached COMPLETED with WPA2-PSK and CCMP. OpenWrt reported associated and authorized. |
| DHCP | The station received a lease through wlan0. OpenWrt recorded the matching request and acknowledgement on br-lan. |
| Data path | The route used wlan0 and the LAN gateway replied. Disconnecting Wi-Fi stopped replies while the relay TCP connection remained established and its peer still answered. Rejoining restored replies. A second disconnect reproduced the loss. |

## Limits

OpenWrt supplied DHCP only for this isolated trial. In the actual lab Wrenway must supply it through the adopted access point and switch trunk. Restrict the relay link to its transport in that fixture. This test did not verify Wrenway adoption, per-device VLANs, setup Wi-Fi, automatic channel selection, multiple access points, fast handover or physical radio behaviour. Report those independently.
