//! DNS (pure): the one question the internet check asks, an A record for the check host, and the
//! addresses in the answer. A hand-built query on a socket bound to the port is all the check
//! needs, so the HAL carries no resolver library.

use std::net::Ipv4Addr;

/// The A record type, and the internet class.
const A: u16 = 1;
const IN: u16 = 1;

/// A query for `name`'s A records, with `id`, asking for recursion.
pub fn query(id: u16, name: &str) -> Vec<u8> {
    let mut message = Vec::with_capacity(12 + name.len() + 6);
    message.extend(id.to_be_bytes());
    // Flags: a standard query, recursion desired. One question, no records.
    message.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.') {
        message.push(label.len() as u8);
        message.extend(label.as_bytes());
    }
    message.push(0);
    message.extend(A.to_be_bytes());
    message.extend(IN.to_be_bytes());
    message
}

/// The A records in `message`, the answer to the query with `id`. `None` when it is no answer to
/// that query, so the caller waits on; an error when it answers with none, or can't be read.
pub fn answer(id: u16, message: &[u8]) -> Result<Option<Vec<Ipv4Addr>>, String> {
    let short = || "the answer is cut short".to_string();
    let u16_at = |at: usize| message.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or_else(short);
    if message.len() < 12 {
        return Ok(None);
    }
    let flags = u16_at(2)?;
    let is_response = flags & 0x8000 != 0;
    if u16_at(0)? != id || !is_response {
        return Ok(None);
    }
    match flags & 0x000f {
        0 => {}
        3 => return Err("the name doesn't exist (NXDOMAIN)".into()),
        2 => return Err("the server failed (SERVFAIL)".into()),
        5 => return Err("the server refused (REFUSED)".into()),
        code => return Err(format!("the server answered with error {code}")),
    }
    let (questions, answers) = (u16_at(4)?, u16_at(6)?);
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(message, at).ok_or_else(short)? + 4;
    }
    let mut addresses = Vec::new();
    for _ in 0..answers {
        at = skip_name(message, at).ok_or_else(short)?;
        let (kind, class, length) = (u16_at(at)?, u16_at(at + 2)?, usize::from(u16_at(at + 8)?));
        let data = message.get(at + 10..at + 10 + length).ok_or_else(short)?;
        if (kind, class) == (A, IN)
            && let Ok(octets) = <[u8; 4]>::try_from(data)
        {
            addresses.push(Ipv4Addr::from(octets));
        }
        at += 10 + length;
    }
    if addresses.is_empty() {
        return Err("the answer holds no address".into());
    }
    Ok(Some(addresses))
}

/// Where the name at `at` ends: after its labels and the empty one, or after a pointer to the rest.
fn skip_name(message: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let length = *message.get(at)?;
        match length {
            0 => return Some(at + 1),
            _ if length & 0xc0 == 0xc0 => return message.get(at + 1).map(|_| at + 2),
            _ => at += 1 + usize::from(length),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The query for `github.com` with id 0x1234, as on the wire.
    const QUERY: &[u8] = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\
                           \x06github\x03com\x00\x00\x01\x00\x01";

    /// The query, answered with `flags` and `answers`.
    fn answered(flags: [u8; 2], answers: &[&[u8]]) -> Vec<u8> {
        let mut message = QUERY.to_vec();
        message[2..4].copy_from_slice(&flags);
        message[7] = answers.len() as u8;
        for answer in answers {
            message.extend(*answer);
        }
        message
    }

    // Records as on the wire, each naming its owner by a pointer to the question's name.
    const CNAME: &[u8] = b"\xc0\x0c\x00\x05\x00\x01\x00\x00\x00\x3c\x00\x06\x03www\xc0\x0c";
    const FIRST: &[u8] = b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x3c\x00\x04\xcb\x00\x71\x0a";
    const SECOND: &[u8] = b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x3c\x00\x04\xcb\x00\x71\x0b";

    #[test]
    fn the_query_asks_for_the_hosts_a_records_with_recursion() {
        assert_eq!(query(0x1234, "github.com"), QUERY);
        assert_eq!(query(0x1234, "github.com."), QUERY);
    }

    #[test]
    fn the_answer_gives_every_a_record_and_passes_over_the_rest() {
        let message = answered([0x81, 0x80], &[CNAME, FIRST, SECOND]);

        let addresses = answer(0x1234, &message).unwrap();

        assert_eq!(addresses, Some(vec!["203.0.113.10".parse().unwrap(), "203.0.113.11".parse().unwrap()]));
    }

    #[test]
    fn a_message_that_isnt_the_answer_to_this_query_is_waited_past() {
        let message = answered([0x81, 0x80], &[FIRST]);

        assert_eq!(answer(0x4321, &message), Ok(None), "another id");
        assert_eq!(answer(0x1234, QUERY), Ok(None), "a query, not an answer");
        assert_eq!(answer(0x1234, &message[..5]), Ok(None), "no header");
    }

    #[test]
    fn an_error_an_empty_answer_or_one_cut_short_is_no_address() {
        let nxdomain = answered([0x81, 0x83], &[]);
        let refused = answered([0x81, 0x85], &[]);
        let empty = answered([0x81, 0x80], &[CNAME]);
        let cut = answered([0x81, 0x80], &[FIRST]);

        assert_eq!(answer(0x1234, &nxdomain), Err("the name doesn't exist (NXDOMAIN)".into()));
        assert_eq!(answer(0x1234, &refused), Err("the server refused (REFUSED)".into()));
        assert_eq!(answer(0x1234, &empty), Err("the answer holds no address".into()));
        assert_eq!(answer(0x1234, &cut[..cut.len() - 2]), Err("the answer is cut short".into()));
    }
}
