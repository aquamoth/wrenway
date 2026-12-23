#!/bin/sh
# Written by the Wrenway HAL: what udhcpc does with a lease on a port that isn't served. The lease's
# routes go into the port's own table (TABLE), which only the WAN's rule picks, and the lease into a
# file the HAL reads (RECORD). A lease from the box's own DHCP server (DENY) is left alone.
ip4="ip -4"

gone() {
	$ip4 address flush dev "$interface"
	$ip4 route flush table "$TABLE"
	rm -f "$RECORD"
} 2>/dev/null

case "$1" in
deconfig)
	rm -f "$RECORD.denied"
	gone
	;;
bound | renew)
	if [ -n "$DENY" ] && [ "$serverid" = "$DENY" ]; then
		gone
		: >"$RECORD.denied"
		exit 0
	fi
	held=$($ip4 -o address show dev "$interface" | sed -n 's/.* inet \([0-9./]*\) .*/\1/p')
	[ "$held" = "$ip/$mask" ] || $ip4 address flush dev "$interface"
	$ip4 address replace "$ip/$mask" brd + dev "$interface" noprefixroute valid_lft "$lease" preferred_lft "$lease"
	$ip4 route replace "$(ipcalc.sh "$ip/$mask" | sed -n 's/^NETWORK=//p')/$mask" dev "$interface" \
		scope link src "$ip" table "$TABLE"
	gateway="${router%% *}"
	# Classless static routes (option 121) stand in for the router option (RFC 3442).
	if [ -n "$staticroutes" ]; then
		gateway=
		set -- $staticroutes
		while [ $# -ge 2 ]; do
			if [ "$2" = 0.0.0.0 ]; then
				$ip4 route replace "$1" dev "$interface" scope link src "$ip" table "$TABLE"
			else
				$ip4 route replace "$2" dev "$interface" scope link src "$ip" table "$TABLE"
				$ip4 route replace "$1" via "$2" dev "$interface" src "$ip" table "$TABLE"
			fi
			[ "$1" = 0.0.0.0/0 ] && gateway="$2"
			shift 2
		done
	elif [ -n "$gateway" ]; then
		$ip4 route replace "$gateway" dev "$interface" scope link src "$ip" table "$TABLE"
		$ip4 route replace default via "$gateway" dev "$interface" src "$ip" table "$TABLE"
	fi
	{
		printf 'address=%s\nprefix=%s\ngateway=%s\nserver=%s\n' "$ip" "$mask" "$gateway" "$serverid"
		for server in $dns; do echo "dns=$server"; done
	} >"$RECORD.new" && mv "$RECORD.new" "$RECORD"
	;;
esac
