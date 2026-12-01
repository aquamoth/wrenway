//! The nftables ruleset. The HAL owns all of it, so it is loaded whole, in one transaction that
//! starts with `flush ruleset`: whatever was there before, the image's closed ruleset included, is
//! replaced at once, and connection tracking (with each connection's NAT) lives through it.
//!
//! So far it holds NAT: what leaves through the WAN port takes the WAN lease's address. Forwarding
//! itself is the kernel's (`net.ipv4.ip_forward`). Ports are matched by name, since a replugged USB
//! NIC is a new interface.

/// The first line of the ruleset: whatever was loaded before goes, in the same transaction.
pub const FLUSH: &str = "flush ruleset\n";

/// The HAL's one inet table.
pub const TABLE: &str = "wrenway";

/// The ruleset, with NAT out of `wan` (the WAN port's interface now) when there is one.
pub fn ruleset(wan: Option<&str>) -> String {
    let masquerade = wan.map(|wan| format!("\t\toifname \"{wan}\" masquerade\n")).unwrap_or_default();
    format!(
        "{FLUSH}\
         table inet {TABLE} {{\n\
         \tchain postrouting {{\n\
         \t\ttype nat hook postrouting priority srcnat; policy accept;\n\
         {masquerade}\
         \t}}\n\
         }}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_leaves_through_the_wan_port_is_masqueraded_as_its_lease() {
        assert_eq!(
            ruleset(Some("wp1")),
            "flush ruleset\n\
             table inet wrenway {\n\
             \tchain postrouting {\n\
             \t\ttype nat hook postrouting priority srcnat; policy accept;\n\
             \t\toifname \"wp1\" masquerade\n\
             \t}\n\
             }\n"
        );
    }

    #[test]
    fn with_no_wan_nothing_is_masqueraded() {
        assert!(!ruleset(None).contains("masquerade"));
    }
}
