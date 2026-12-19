#!/bin/sh
# Run on the box, as root, by `cargo xtask lab wifi radio`, over SSH from the client, from the
# directory it unpacked: gives the box its radio, a simulated one on the Wi-Fi lab's medium. Its
# cable to the medium (the lab just plugged it in) gets the medium's address; mac80211_hwsim, built
# to serve one network at a time (lab/wifi/hwsim.patch), is loaded with no radio; vwifi-client makes
# the radio and carries its frames. The HAL tells the core whether the box has a radio as they meet,
# so both start again, as `lab deploy` starts them. Prints the network the radio serves.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
air=02:00:00:00:10:04
radio=02:00:00:00:30:01

# The interface with the hardware address $1, waiting up to 10 seconds for it.
named() {
    for _ in $(seq 40); do
        for dir in /sys/class/net/*; do
            if [ "$(cat "$dir/address")" = "$1" ]; then
                basename "$dir"
                return 0
            fi
        done
        sleep 0.25
    done
    return 1
}

nic=$(named $air) || { echo "the box has no cable to the medium"; exit 1; }
ip link set "$nic" up
ip addr replace 192.0.2.4/29 dev "$nic"

# Built here, it taints the kernel as out of tree (O): Debian's own serves networks without limit.
if ! grep -qs O /sys/module/mac80211_hwsim/taint; then
    systemctl stop wrenway-lab-radio.service 2>/dev/null || true
    if [ -d /sys/module/mac80211_hwsim ]; then rmmod mac80211_hwsim; fi
    modprobe mac80211
    insmod "$here/mac80211_hwsim.ko" radios=0
fi
if ! systemctl --quiet is-active wrenway-lab-radio.service; then
    systemctl reset-failed wrenway-lab-radio.service 2>/dev/null || true
    systemd-run --quiet --unit=wrenway-lab-radio --description="Wrenway lab: the box's radio" \
        "$here/vwifi-client" 192.0.2.1 --number 1 --mac $radio
fi
wlan=$(named $radio) || { echo "the radio didn't appear: journalctl -u wrenway-lab-radio says why"; exit 1; }
iw phy "$(basename "$(readlink -f "/sys/class/net/$wlan/phy80211")")" info | grep -A1 'valid interface combinations' | tail -n1

timeout 60 systemctl --no-warn stop wrenway-core.service
timeout 60 systemctl restart wrenway-hal.service
timeout 60 systemctl start wrenway-core.service
for _ in $(seq 120); do
    ssid=$(iw dev "$wlan" info | sed -n 's/^[[:space:]]*ssid //p')
    if [ -n "$ssid" ]; then
        echo "SERVES $ssid"
        exit 0
    fi
    sleep 0.5
done
echo "the radio serves no network within a minute: journalctl -u wrenway-hal -u wrenway-wifi says why"
exit 1
