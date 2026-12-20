#!/bin/sh
# BusyBox udhcpc's script for the Pi smoke suite's client (lab/smoke.rs): it takes the lease it is
# given on its interface, with its default route, and prints it for the suite to read.
case "$1" in
deconfig)
    ip address flush dev "$interface"
    ;;
bound | renew)
    ip address flush dev "$interface"
    ip address add "$ip/$mask" dev "$interface"
    set -- $router
    ip route replace default via "$1" dev "$interface"
    echo "LEASE $ip/$mask $1"
    ;;
esac
exit 0
