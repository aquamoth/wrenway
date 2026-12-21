# Wrenway bridge guard. UCI rolls the trusted port back with the VLANs.
uplink="$(uci -q get firewall.wrenway_guard.uplink)"
case "$uplink" in
    ''|*[!0-9]*) uplink=0 ;;
esac
/usr/sbin/nft -f - <<RULES
add table bridge wrenway
delete table bridge wrenway
table bridge wrenway {
 chain ingress {
  type filter hook prerouting priority -300; policy accept;
  iifname "lan$uplink" accept
  ether type ip udp sport 67 drop
  ether type ip6 icmpv6 type nd-router-advert drop
  vlan type ip udp sport 67 drop
  vlan type ip6 icmpv6 type nd-router-advert drop
 }
}
RULES
