# Wrenway bridge guard. UCI rolls the trusted port back with the VLANs.
uplink="$(uci -q get firewall.wrenway_guard.device)"
# A rollback can restore the older numbered-only settings.
[ -n "$uplink" ] || uplink="lan$(uci -q get firewall.wrenway_guard.uplink)"
case "$uplink" in
    wan|eth0|eth1) ;;
    lan*) case "${uplink#lan}" in ''|*[!0-9]*) uplink=none ;; esac ;;
    *) uplink=none ;;
esac
# Replies for Wi-Fi enter twice. The physical bridge already checked them before
# its VLAN device carries them into the group bridge. Radio ingress is still filtered.
/usr/sbin/nft -f - <<RULES
add table bridge wrenway
delete table bridge wrenway
table bridge wrenway {
 chain ingress {
  type filter hook prerouting priority -300; policy accept;
  iifname "$uplink" accept
  iifname "br-lan.*" meta ibrname "br-ww*" accept
  ether type ip udp sport 67 drop
  ether type ip6 icmpv6 type nd-router-advert drop
  vlan type ip udp sport 67 drop
  vlan type ip6 icmpv6 type nd-router-advert drop
 }
}
RULES
