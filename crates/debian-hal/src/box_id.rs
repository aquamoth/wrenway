//! Which box this is: the id the handshake names it by (pure).
//!
//! The same on every boot and every install on the box, and on no other box, so a configuration file
//! made on one box can be told from one made on another. It is derived as systemd derives an
//! application's own machine ID (`sd_id128_get_machine_app_specific`): HMAC-SHA256 keyed with the
//! box's machine ID, over Wrenway's own application id ([`APP_ID`]), cut to 128 bits and made a v4
//! UUID. The image takes its machine ID from the firmware's UUID, so the id follows the board, and
//! neither the machine ID nor the firmware's UUID ever leaves the box: an application's id can't be
//! turned back into them. A box whose firmware gives no usable UUID (none, or all zeros) has its id
//! derived the same way from the hardware address of its first built-in NIC instead.

use ring::hmac;

/// Wrenway's application id: what `systemd-id128 machine-id --app-specific=` takes. Fixed for good;
/// a new one would make every box another box.
pub const APP_ID: [u8; 16] =
    [0x7f, 0x3b, 0x9c, 0x2e, 0x5a, 0x41, 0x4d, 0x8e, 0xb6, 0xf0, 0x1c, 0x2d, 0x3e, 0x4a, 0x5b, 0x69];

/// The box's id from the text of `/etc/machine-id` (32 hex digits), or `None` when it holds no usable
/// machine ID: empty, unreadable as one, or all zeros.
pub fn from_machine_id(text: &str) -> Option<String> {
    let text = text.trim();
    if text.len() != 32 {
        return None;
    }
    let bytes: Vec<u8> =
        (0..16).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16)).collect::<Result<_, _>>().ok()?;
    if bytes.iter().all(|b| *b == 0) {
        return None;
    }
    Some(app_specific(&bytes))
}

/// The box's id from a NIC's hardware address (`aa:bb:cc:dd:ee:ff`), when the firmware gives no
/// machine ID; `None` for an address that doesn't read, or is all zeros.
pub fn from_hardware_address(address: &str) -> Option<String> {
    let bytes: Vec<u8> = address.trim().split(':').map(|b| u8::from_str_radix(b, 16)).collect::<Result<_, _>>().ok()?;
    if bytes.len() != 6 || bytes.iter().all(|b| *b == 0) {
        return None;
    }
    Some(app_specific(&bytes))
}

/// `key`'s id for Wrenway, as systemd works out an application's own machine ID: 32 hex digits.
fn app_specific(key: &[u8]) -> String {
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), &APP_ID);
    let mut id: [u8; 16] = tag.as_ref()[..16].try_into().expect("SHA-256 is 32 bytes");
    // A v4 UUID, of the RFC's variant, as systemd makes it.
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    id.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A made-up machine ID. The derivation was checked against `systemd-id128 machine-id
    // --app-specific=7f3b9c2e5a414d8eb6f01c2d3e4a5b69` on a real one, which gave the same as this code.
    const MACHINE_ID: &str = "00112233445566778899aabbccddeeff\n";

    #[test]
    fn the_id_is_the_machine_ids_application_id_for_wrenway_as_systemd_works_it_out() {
        assert_eq!(from_machine_id(MACHINE_ID).as_deref(), Some(EXPECTED));
    }

    #[test]
    fn no_usable_machine_id_gives_none() {
        assert_eq!(from_machine_id(""), None);
        assert_eq!(from_machine_id("uninitialized\n"), None);
        assert_eq!(from_machine_id("00000000000000000000000000000000"), None);
    }

    #[test]
    fn a_hardware_address_gives_an_id_of_its_own_which_isnt_the_address() {
        let id = from_hardware_address("02:00:00:00:00:01").unwrap();
        assert_eq!(id.len(), 32);
        assert!(!id.contains("020000000001"));
        assert_ne!(Some(id), from_hardware_address("02:00:00:00:00:02"));
        assert_eq!(from_hardware_address("00:00:00:00:00:00"), None);
        assert_eq!(from_hardware_address("not one"), None);
    }

    const EXPECTED: &str = "348eaa21bf374bdca46dcd4ef3b32565";
}
