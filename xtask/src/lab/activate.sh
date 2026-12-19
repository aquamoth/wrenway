# Sent to the simulated station's BusyBox shell by lab wifi activate, once it is on the box's setup
# Wi-Fi: it takes setup over, saves the admin password (read with echo off), asks for the household
# Wi-Fi the box suggests, and activates, as the wizard does. Each step prints its HTTP status. Its
# session stays in its cookie jar, so a later run on the same box goes on with it.
set -e
umask 077
stty -echo
trap 'stty echo' EXIT
printf '\nECHO-%s\n' OFF
read -r -t 10 password
stty echo
trap - EXIT
echo "TAKEOVER-$(api -X POST "https://$r/api/v1/setup/takeover")"
echo "PASSWORD-$(api -X POST -H 'content-type: application/json' \
    -d "{\"spec\":{\"password\":\"$password\",\"time_zone\":\"UTC\"}}" "https://$r/api/v1/accounts")"
echo "WIFI-$(api "https://$r/api/v1/wifi") $(cat /tmp/answer)"
echo "ACTIVATE-$(api --max-time 8 -X POST "https://$r/api/v1/setup/activate")"
