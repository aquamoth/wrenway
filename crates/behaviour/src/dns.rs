//! Just enough of DNS for a client to ask for a name's IPv4 addresses, over plain DNS or mDNS, and
//! read the answer with its TTLs, whoever it comes from. (`dig` drops an mDNS responder's answer,
//! which comes from the responder's own address rather than the multicast group it was asked at.)

use std::net::Ipv4Addr;

/// A query for `name`'s IPv4 addresses (`A`, class `IN`), with `id`, asking for recursion.
pub fn query(id: u16, name: &str) -> Vec<u8> {
    let mut message = Vec::with_capacity(32 + name.len());
    message.extend(id.to_be_bytes());
    // Recursion desired; one question, nothing else.
    message.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.') {
        message.push(u8::try_from(label.len()).expect("a label of at most 63 bytes"));
        message.extend(label.as_bytes());
    }
    message.extend([0, 0, 1, 0, 1]);
    message
}

/// The IPv4 addresses in the answer to the query with `id`, each with its TTL in seconds, or why
/// there are none: an error code (`NXDOMAIN`, `SERVFAIL`, `REFUSED`, …), or a message that isn't
/// such an answer.
pub fn records(id: u16, message: &[u8]) -> Result<Vec<(Ipv4Addr, u32)>, String> {
    let short = || format!("an answer cut short: {message:02x?}");
    let u16_at = |at: usize| message.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or_else(short);
    if u16_at(0)? != id {
        return Err(format!("an answer to another query: {message:02x?}"));
    }
    match u16_at(2)? & 0x000f {
        0 => {}
        2 => return Err("SERVFAIL".into()),
        3 => return Err("NXDOMAIN".into()),
        5 => return Err("REFUSED".into()),
        code => return Err(format!("error code {code}")),
    }
    let (questions, answers) = (u16_at(4)?, u16_at(6)?);
    let mut at = 12;
    for _ in 0..questions {
        at = past_name(message, at).ok_or_else(short)? + 4;
    }
    let mut found = Vec::new();
    for _ in 0..answers {
        at = past_name(message, at).ok_or_else(short)?;
        let (kind, length) = (u16_at(at)?, usize::from(u16_at(at + 8)?));
        let ttl = (u32::from(u16_at(at + 4)?) << 16) | u32::from(u16_at(at + 6)?);
        let data = message.get(at + 10..at + 10 + length).ok_or_else(short)?;
        if let (1, Ok(octets)) = (kind, <[u8; 4]>::try_from(data)) {
            found.push((Ipv4Addr::from(octets), ttl));
        }
        at += 10 + length;
    }
    Ok(found)
}

/// Where the name at `at` ends: after its last label, or after a pointer to the rest of it.
fn past_name(message: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let length = *message.get(at)?;
        match length {
            0 => return Some(at + 1),
            _ if length & 0xc0 == 0xc0 => return Some(at + 2),
            _ => at += 1 + usize::from(length),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_asks_for_the_names_ipv4_records() {
        assert_eq!(
            query(0x1234, "router.local"),
            b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x06router\x05local\x00\x00\x01\x00\x01"
        );
    }

    #[test]
    fn the_answers_address_and_ttl_read_after_a_compressed_name() {
        // Unbound's answer for router.home.arpa, as recorded.
        let answer = b"\x12\x34\x85\x80\x00\x01\x00\x01\x00\x00\x00\x00\x06router\x04home\x04arpa\x00\x00\x01\x00\x01\
                       \xc0\x0c\x00\x01\x00\x01\x00\x00\x0e\x10\x00\x04\xc0\xa8\x25\x01";

        assert_eq!(records(0x1234, answer), Ok(vec![(Ipv4Addr::new(192, 168, 37, 1), 3600)]));
    }

    #[test]
    fn an_error_code_another_query_and_a_short_answer_are_no_records() {
        let nxdomain = b"\x12\x34\x81\x83\x00\x00\x00\x00\x00\x00\x00\x00";

        assert_eq!(records(0x1234, nxdomain), Err("NXDOMAIN".into()));
        assert!(records(0x4321, nxdomain).unwrap_err().starts_with("an answer to another query"));
        assert!(records(0x1234, &nxdomain[..3]).unwrap_err().starts_with("an answer cut short"));
    }
}
