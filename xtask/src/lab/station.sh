# Sent to the simulated station's BusyBox shell by lab wifi join.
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
printf 'ctrl_interface=/run/wpa_supplicant\nnetwork={\n ssid=%s\n psk=%s\n key_mgmt=WPA-PSK FT-PSK\n}\n' "$ssid" "$key" >/tmp/wpa
printf '%s\n' '#!/bin/sh' 'case $1 in' \
    'bound|renew) ip addr flush dev wlan0; ip addr add $ip/$mask dev wlan0; ip route replace default via ${router%% *};; esac' >/tmp/lease
# Renew on each association, even after a group change.
printf '%s\n' '#!/bin/sh' 'killall udhcpc 2>/dev/null' 'ip addr flush dev wlan0' \
    'if [ "$2" = CONNECTED ]; then busybox udhcpc -f -i wlan0 -s /tmp/lease >/tmp/dhcp 2>&1 & fi' >/tmp/rejoin
chmod +x /tmp/lease /tmp/rejoin
wpa_supplicant -B -i wlan0 -c /tmp/wpa -f /tmp/auth
wpa_cli -B -i wlan0 -a /tmp/rejoin
for n in $(seq 1 45); do
    ip -4 addr show dev wlan0 | grep -q 'inet ' && break
    sleep 1
done
iw dev wlan0 link
ip -4 addr show dev wlan0
