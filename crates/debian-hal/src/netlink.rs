//! Netlink's own form (pure): the messages in a datagram, and the attributes in a message, as
//! netfilter's subsystems send them. What they mean is each reader's: [`crate::drift`]'s, for the
//! changes to the ruleset, and [`crate::servers`]', for the connections and the packets copied. The
//! [`socket`] they come on is Linux's.

#[cfg(target_os = "linux")]
pub mod socket;

/// The header of a message, `nlmsghdr`: length (u32), type (u16), flags (u16), sequence (u32), port
/// (u32), all native.
pub const HEADER: usize = 16;

/// Netfilter's own header after it, `nfgenmsg`: family (u8), version (u8), resource (u16, big endian).
pub const NETFILTER_HEADER: usize = 4;

/// Each message in `datagram`: its type, and what follows its header. One cut short ends them.
pub fn messages(datagram: &[u8]) -> Vec<(u16, &[u8])> {
    let mut messages = Vec::new();
    let mut rest = datagram;
    while rest.len() >= HEADER {
        let length = u32::from_ne_bytes(rest[0..4].try_into().expect("4 bytes")) as usize;
        if length < HEADER || length > rest.len() {
            break;
        }
        messages.push((u16::from_ne_bytes([rest[4], rest[5]]), &rest[HEADER..length]));
        rest = &rest[align(length).min(rest.len())..];
    }
    messages
}

/// The attributes in `bytes`: each one's type (without its flags) and value.
pub fn attributes(mut bytes: &[u8]) -> Vec<(u16, &[u8])> {
    let mut attributes = Vec::new();
    while bytes.len() >= 4 {
        let length = usize::from(u16::from_ne_bytes([bytes[0], bytes[1]]));
        let kind = u16::from_ne_bytes([bytes[2], bytes[3]]) & 0x3fff;
        if length < 4 || length > bytes.len() {
            break;
        }
        attributes.push((kind, &bytes[4..length]));
        bytes = &bytes[align(length).min(bytes.len())..];
    }
    attributes
}

/// The message of type `kind` with `flags`, holding `payload`.
pub fn message(kind: u16, flags: u16, payload: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(HEADER + payload.len());
    message.extend(((HEADER + payload.len()) as u32).to_ne_bytes());
    message.extend(kind.to_ne_bytes());
    message.extend(flags.to_ne_bytes());
    message.extend([0; 8]);
    message.extend(payload);
    message.resize(align(message.len()), 0);
    message
}

/// The attribute of type `kind` holding `value`.
pub fn attribute(kind: u16, value: &[u8]) -> Vec<u8> {
    let mut attribute = Vec::with_capacity(align(4 + value.len()));
    attribute.extend(((4 + value.len()) as u16).to_ne_bytes());
    attribute.extend(kind.to_ne_bytes());
    attribute.extend(value);
    attribute.resize(align(attribute.len()), 0);
    attribute
}

fn align(length: usize) -> usize {
    (length + 3) & !3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_datagram_reads_as_its_messages_and_a_message_as_its_attributes() {
        let datagram =
            [message(7, 0, &[attribute(1, b"abc"), attribute(0x8002, b"12345")].concat()), message(8, 0, b"")].concat();

        let messages = messages(&datagram);

        assert_eq!(messages.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(), [7, 8]);
        assert_eq!(attributes(messages[0].1), [(1, b"abc".as_slice()), (2, b"12345".as_slice())], "without its flags");
    }

    #[test]
    fn what_is_cut_short_is_left_out() {
        let whole = message(7, 0, &attribute(1, b"abcd"));

        assert_eq!(messages(&whole[..whole.len() - 1]), []);
        assert_eq!(messages(&whole[..10]), []);
        assert_eq!(attributes(&attribute(1, b"abcd")[..6]), []);
    }
}
