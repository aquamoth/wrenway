# Sent to the simulated station's BusyBox shell by lab wifi join: the name in hex, then the derived
# key, or `-` for an open network such as the box's own setup Wi-Fi.
set -e
umask 077
stty -echo
trap 'stty echo' EXIT
printf '\nECHO-%s\n' OFF
read -r -t 10 ssid key
stty echo
trap - EXIT
killall wpa_cli wpa_supplicant udhcpc 2>/dev/null || true
sleep 1
ip link set wlan0 up
ip addr flush dev wlan0
# A fresh scan, so no network the radio served before under the same BSSID lingers in the cache.
iw dev wlan0 scan flush >/dev/null 2>&1 || true
if [ "$key" = - ]; then
    printf 'ctrl_interface=/run/wpa_supplicant\nnetwork={\n ssid=%s\n key_mgmt=NONE\n}\n' "$ssid" >/tmp/wpa
else
    printf 'ctrl_interface=/run/wpa_supplicant\nnetwork={\n ssid=%s\n psk=%s\n key_mgmt=WPA-PSK FT-PSK\n}\n' "$ssid" "$key" >/tmp/wpa
fi
# The router's address, for lab wifi activate.
printf '%s\n' '#!/bin/sh' 'case $1 in' \
    'bound|renew) ip addr flush dev wlan0; ip addr add $ip/$mask dev wlan0; ip route replace default via ${router%% *}; echo ${router%% *} >/tmp/router;; esac' >/tmp/lease
# Renew on each association, even after a group change.
printf '%s\n' '#!/bin/sh' 'killall udhcpc 2>/dev/null' 'ip addr flush dev wlan0' \
    'if [ "$2" = CONNECTED ]; then busybox udhcpc -f -i wlan0 -s /tmp/lease >/tmp/dhcp 2>&1 & fi' >/tmp/rejoin
chmod +x /tmp/lease /tmp/rejoin
start() {
    wpa_supplicant -B -i wlan0 -c /tmp/wpa -f /tmp/auth
    wpa_cli -B -i wlan0 -a /tmp/rejoin
}
start
for n in $(seq 1 45); do
    ip -4 addr show dev wlan0 | grep -q 'inet ' && break
    # Just after a radio served another network under the same BSSID, the station may not find this
    # one until it starts over.
    if [ $((n % 15)) = 0 ] && ! iw dev wlan0 link | grep -q Connected; then
        killall wpa_cli wpa_supplicant 2>/dev/null || true
        sleep 1
        start
    fi
    sleep 1
done
iw dev wlan0 link
ip -4 addr show dev wlan0
