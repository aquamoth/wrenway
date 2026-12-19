//! Which box this is: the id the handshake names it by, and its model, as the firmware or the board
//! says (pure).
//!
//! **The id** is the same on every boot and every install on the box, and on no other box, so a
//! configuration file made on one box can be told from one made on another. It is derived as systemd
//! derives an application's own machine ID (`sd_id128_get_machine_app_specific`): HMAC-SHA256 keyed
//! with what tells the box apart, over Wrenway's own application id ([`APP_ID`]), cut to 128 bits and
//! made a v4 UUID. An application's id can't be turned back into its key, so what tells the box apart
//! never leaves it. That is, in this order ([`choose`]):
//!
//! 1. the firmware's UUID (SMBIOS, `/sys/class/dmi/id/product_uuid`, which only root reads), read by
//!    the HAL itself: not the machine ID, which the image takes from it but which systemd makes up
//!    afresh at every boot when the firmware gives none. All zeros or all ones is none;
//! 2. the board's serial number, from its device tree (`/proc/device-tree/serial-number`), where
//!    there is no SMBIOS, as on a Raspberry Pi. The Pi image's initrd makes the machine ID from it
//!    ([`machine_id_from_serial_number`]), and the id is the one that machine ID gives;
//! 3. the hardware address of port 1's NIC, whatever bus it is on;
//! 4. the machine ID, as a container or a developer's computer has its own. On the image it comes
//!    last: without a firmware UUID or a serial number it is made up at every boot.
//!
//! The firmware's UUID and the board's serial number give the id the machine ID gave when the image
//! took it from them, so a box keeps its id.
//!
//! **The model** is the firmware's maker and product name (`sys_vendor`, `product_name`), as a
//! person reads them on the box, else the board's own name for itself, from its device tree
//! (`/proc/device-tree/model`): a restore from another box names it in its warning ([`model`]).

use ring::{digest, hmac};

/// Wrenway's application id: what `systemd-id128 machine-id --app-specific=` takes. Fixed for good;
/// a new one would make every box another box.
pub const APP_ID: [u8; 16] =
    [0x7f, 0x3b, 0x9c, 0x2e, 0x5a, 0x41, 0x4d, 0x8e, 0xb6, 0xf0, 0x1c, 0x2d, 0x3e, 0x4a, 0x5b, 0x69];

/// The firmware's UUID, under sysfs.
pub const PRODUCT_UUID: &str = "class/dmi/id/product_uuid";
/// The firmware's maker, under sysfs.
pub const SYS_VENDOR: &str = "class/dmi/id/sys_vendor";
/// The firmware's product name, under sysfs.
pub const PRODUCT_NAME: &str = "class/dmi/id/product_name";
/// The board's serial number, under sysfs: its device tree's, which `/proc/device-tree` is too.
pub const SERIAL_NUMBER: &str = "firmware/devicetree/base/serial-number";
/// The board's name for itself, under sysfs, from its device tree.
pub const BOARD_MODEL: &str = "firmware/devicetree/base/model";

/// The box's id, from the first that is usable of: the firmware's UUID (the text of
/// [`PRODUCT_UUID`]), the board's serial number (the text of [`SERIAL_NUMBER`]), the hardware
/// address of port 1's NIC, and the text of `/etc/machine-id`. `None` when none is.
pub fn choose(
    firmware_uuid: Option<&str>,
    serial_number: Option<&str>,
    port_1: Option<&str>,
    machine_id: Option<&str>,
) -> Option<String> {
    firmware_uuid
        .and_then(from_firmware_uuid)
        .or_else(|| serial_number.and_then(from_serial_number))
        .or_else(|| port_1.and_then(from_hardware_address))
        .or_else(|| machine_id.and_then(from_machine_id))
}

/// The box's id from the firmware's UUID (`00112233-4455-6677-8899-aabbccddeeff`), or `None` when it
/// gives none: empty, unreadable, all zeros or all ones.
pub fn from_firmware_uuid(text: &str) -> Option<String> {
    id128(&text.trim().replace('-', "")).map(|bytes| app_specific(&bytes))
}

/// The box's id from the board's serial number, as its device tree has it: the id of the machine
/// ID it gives ([`machine_id_from_serial_number`]). `None` when it has none.
pub fn from_serial_number(text: &str) -> Option<String> {
    from_machine_id(&machine_id_from_serial_number(text)?)
}

/// The machine ID the board's serial number gives, as the Raspberry Pi image's initrd makes it
/// (`image/raspberry-pi/initrd/usr/lib/wrenway/machine-id-from-serial`): the first 128 bits of the
/// SHA-256 of the serial number, its NULs and white space left out, as 32 hex digits. `None` when it
/// is empty or all zeros, which no board is named by.
pub fn machine_id_from_serial_number(text: &str) -> Option<String> {
    let serial: String = text.chars().filter(|c| *c != '\0' && !c.is_whitespace()).collect();
    if serial.chars().all(|c| c == '0') {
        return None;
    }
    let hash = digest::digest(&digest::SHA256, serial.as_bytes());
    Some(hash.as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect())
}

/// The box's id from the text of `/etc/machine-id` (32 hex digits), or `None` when it holds no usable
/// machine ID: empty, unreadable as one, all zeros or all ones.
pub fn from_machine_id(text: &str) -> Option<String> {
    id128(text.trim()).map(|bytes| app_specific(&bytes))
}

/// The box's id from a NIC's hardware address (`aa:bb:cc:dd:ee:ff`); `None` for an address that
/// doesn't read, or is all zeros.
pub fn from_hardware_address(address: &str) -> Option<String> {
    let bytes: Vec<u8> = address.trim().split(':').map(|b| u8::from_str_radix(b, 16)).collect::<Result<_, _>>().ok()?;
    if bytes.len() != 6 || bytes.iter().all(|b| *b == 0) {
        return None;
    }
    Some(app_specific(&bytes))
}

/// The box's model, from the firmware's maker and product name: "Example Corp Example Box", the
/// maker left out when the product name says it already, and either left out when it is one of the
/// placeholders firmware ships with ("To be filled by O.E.M.", "System Product Name", …). Else the
/// board's name for itself, from its device tree (the text of [`BOARD_MODEL`]): "Raspberry Pi 5
/// Model B Rev 1.0". Empty when none says anything.
pub fn model(vendor: Option<&str>, product: Option<&str>, board: Option<&str>) -> String {
    match (said(vendor), said(product)) {
        (Some(vendor), Some(product)) if product.to_lowercase().starts_with(&vendor.to_lowercase()) => product.into(),
        (Some(vendor), Some(product)) => format!("{vendor} {product}"),
        (Some(one), None) | (None, Some(one)) => one.into(),
        (None, None) => said(board.map(|text| text.trim_end_matches('\0'))).unwrap_or_default().into(),
    }
}

/// `text`, trimmed, unless it says nothing: empty, or a placeholder.
fn said(text: Option<&str>) -> Option<&str> {
    let text = text.unwrap_or_default().trim();
    (!text.is_empty() && !PLACEHOLDERS.iter().any(|p| p.eq_ignore_ascii_case(text))).then_some(text)
}

/// What firmware puts where it has nothing to say.
const PLACEHOLDERS: [&str; 10] = [
    "To be filled by O.E.M.",
    "To Be Filled By O.E.M.",
    "System manufacturer",
    "System Product Name",
    "Default string",
    "Not Applicable",
    "Not Specified",
    "None",
    "OEM",
    "O.E.M.",
];

/// 16 bytes from 32 hex digits, unless they are all zeros or all ones, which say no id.
fn id128(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    if bytes.iter().all(|b| *b == 0) || bytes.iter().all(|b| *b == 0xff) {
        return None;
    }
    Some(bytes)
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
    // The same id, as the firmware's UUID in sysfs.
    const FIRMWARE_UUID: &str = "00112233-4455-6677-8899-AABBCCDDEEFF\n";
    const EXPECTED: &str = "348eaa21bf374bdca46dcd4ef3b32565";

    // A made-up serial number, as a board's device tree has it, ending in a NUL; and the machine ID
    // it gives: `printf '%s' 1000000012345678 | sha256sum | cut -c1-32`, as the Pi image's initrd
    // works it out.
    const SERIAL_NUMBER: &str = "1000000012345678\0";
    const SERIAL_MACHINE_ID: &str = "f1df9df7db4b760582114013f43c07be";
    const PORT_1: &str = "02:00:00:00:00:01\n";

    #[test]
    fn the_id_is_the_machine_ids_application_id_for_wrenway_as_systemd_works_it_out() {
        assert_eq!(from_machine_id(MACHINE_ID).as_deref(), Some(EXPECTED));
    }

    #[test]
    fn the_firmwares_uuid_gives_the_id_its_machine_id_gave_so_a_box_keeps_its_id() {
        assert_eq!(from_firmware_uuid(FIRMWARE_UUID).as_deref(), Some(EXPECTED));
    }

    #[test]
    fn the_boards_serial_number_gives_the_machine_id_the_pi_images_initrd_makes() {
        assert_eq!(machine_id_from_serial_number(SERIAL_NUMBER).as_deref(), Some(SERIAL_MACHINE_ID));
        assert_eq!(machine_id_from_serial_number("1000000012345678\n").as_deref(), Some(SERIAL_MACHINE_ID));
        assert_eq!(machine_id_from_serial_number("0000000000000000\0"), None);
        assert_eq!(machine_id_from_serial_number("\0"), None);
    }

    #[test]
    fn the_boards_serial_number_gives_the_id_its_machine_id_gives_so_a_box_keeps_its_id() {
        assert_eq!(from_serial_number(SERIAL_NUMBER), from_machine_id(SERIAL_MACHINE_ID));
        assert_ne!(from_serial_number(SERIAL_NUMBER), from_serial_number("1000000012345679\0"));
        assert_eq!(from_serial_number(""), None);
    }

    #[test]
    fn the_firmwares_uuid_comes_first_then_the_serial_number_then_port_1_then_the_machine_id() {
        let serial = from_serial_number(SERIAL_NUMBER);
        let nic = from_hardware_address(PORT_1);
        let other = "ffeeddccbbaa99887766554433221100";
        assert_eq!(
            choose(Some(FIRMWARE_UUID), Some(SERIAL_NUMBER), Some(PORT_1), Some(other)).as_deref(),
            Some(EXPECTED)
        );
        assert_eq!(choose(None, Some(SERIAL_NUMBER), Some(PORT_1), Some(other)), serial);
        assert_eq!(
            choose(None, None, Some(PORT_1), Some(MACHINE_ID)),
            nic,
            "the machine ID may be made up at every boot"
        );
        assert_eq!(choose(None, None, None, Some(MACHINE_ID)).as_deref(), Some(EXPECTED));
        assert_eq!(choose(None, None, None, None), None);
    }

    #[test]
    fn a_firmware_uuid_of_all_zeros_or_all_ones_or_none_is_passed_over() {
        let serial = from_serial_number(SERIAL_NUMBER);
        for unusable in
            ["00000000-0000-0000-0000-000000000000", "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF", "", "not one\n"]
        {
            assert_eq!(from_firmware_uuid(unusable), None, "{unusable:?}");
            assert_eq!(
                choose(Some(unusable), Some(SERIAL_NUMBER), Some(PORT_1), Some(MACHINE_ID)),
                serial,
                "{unusable:?}"
            );
        }
    }

    #[test]
    fn a_serial_number_of_zeros_or_none_is_passed_over() {
        let nic = from_hardware_address(PORT_1);
        for unusable in ["0000000000000000\0", "", "\0"] {
            assert_eq!(choose(None, Some(unusable), Some(PORT_1), Some(MACHINE_ID)), nic, "{unusable:?}");
        }
    }

    #[test]
    fn port_1_without_a_usable_address_is_passed_over() {
        assert_eq!(choose(None, None, Some("00:00:00:00:00:00\n"), Some(MACHINE_ID)).as_deref(), Some(EXPECTED));
    }

    #[test]
    fn no_usable_machine_id_gives_none() {
        assert_eq!(from_machine_id(""), None);
        assert_eq!(from_machine_id("uninitialized\n"), None);
        assert_eq!(from_machine_id("00000000000000000000000000000000"), None);
        assert_eq!(from_machine_id("ffffffffffffffffffffffffffffffff"), None);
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

    #[test]
    fn the_model_is_the_maker_and_the_product_as_the_firmware_names_them() {
        assert_eq!(model(Some("Example Corp\n"), Some("Example Box\n"), None), "Example Corp Example Box");
        assert_eq!(
            model(Some("Example\n"), Some("Example Box 2\n"), None),
            "Example Box 2",
            "the maker isn't said twice"
        );
        assert_eq!(
            model(Some("QEMU\n"), Some("Standard PC (Q35 + ICH9, 2009)\n"), None),
            "QEMU Standard PC (Q35 + ICH9, 2009)"
        );
    }

    #[test]
    fn a_placeholder_or_nothing_is_left_out() {
        assert_eq!(model(Some("System manufacturer\n"), Some("Example Box\n"), None), "Example Box");
        assert_eq!(model(Some("Example Corp\n"), Some("To be filled by O.E.M.\n"), None), "Example Corp");
        assert_eq!(model(Some("Default string"), Some("default string"), Some("Default string\0")), "");
        assert_eq!(model(None, None, None), "");
    }

    #[test]
    fn without_the_firmwares_names_the_model_is_the_boards_own_name_for_itself() {
        let board = Some("Raspberry Pi 5 Model B Rev 1.0\0");
        assert_eq!(model(None, None, board), "Raspberry Pi 5 Model B Rev 1.0");
        assert_eq!(model(Some("Example Corp\n"), Some("Example Box\n"), board), "Example Corp Example Box");
        assert_eq!(model(Some("Not Specified"), None, board), "Raspberry Pi 5 Model B Rev 1.0");
    }
}
