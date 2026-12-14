//! Which operating system a device likely runs (#224), from what it sent: its DHCP client's vendor
//! class (option 60) and parameter request list (option 55), the name it gave for itself, and the
//! User-Agent of a browser someone signed in from on it. A best guess, never certain: a device may
//! send anything, and the appliance shows it only as the device's default icon (pure).
//!
//! Each source gives a guess of its own, or none, and the first that gives one wins, in this order:
//! the vendor class (`MSFT 5.0` and `android-dhcp-14` name their system), the browser, the
//! parameter request list (whose order differs from one DHCP client to the next), the hostname. A
//! later source may still narrow a guess down within its family, since an earlier one may say too
//! little: a Linux to the distribution or to Android (Chrome on Android asking for a desktop page
//! says Linux), and a Mac to iOS (Safari on an iPad says Mac).
//!
//! The examples in the tests are from the clients' public documentation and from widely published
//! fingerprints, and the busybox one from the behaviour suite's own client; none is from a real
//! household.

use serde::Serialize;

/// The operating system a device likely runs, as the appliance guesses it from what the device sent.
/// A Linux whose distribution it can tell is that distribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LikelyOs {
    Windows,
    Macos,
    Ios,
    Android,
    Linux,
    Ubuntu,
    Debian,
}

/// What a device sent that tells its operating system, as the store keeps it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Evidence<'a> {
    /// Its DHCP client's vendor class (option 60).
    pub vendor_class: Option<&'a str>,
    /// The options its DHCP client asked for (option 55), in its order.
    pub parameter_request_list: &'a [u8],
    /// The name it gave for itself.
    pub hostname: Option<&'a str>,
    /// The User-Agent of the browser someone last signed in from on it.
    pub user_agent: Option<&'a str>,
}

/// The operating system `evidence` tells, if it tells one.
pub fn guess(evidence: &Evidence) -> Option<LikelyOs> {
    let guesses = [
        evidence.vendor_class.and_then(by_vendor_class),
        evidence.user_agent.and_then(by_user_agent),
        by_parameter_request_list(evidence.parameter_request_list),
        evidence.hostname.and_then(by_hostname),
    ];
    let mut guesses = guesses.into_iter().flatten();
    let first = guesses.next()?;
    Some(guesses.fold(first, |so_far, next| if narrows(so_far, next) { next } else { so_far }))
}

/// Whether `specific` says more of a device than `general` without contradicting it.
fn narrows(general: LikelyOs, specific: LikelyOs) -> bool {
    use LikelyOs::*;
    matches!((general, specific), (Linux, Ubuntu | Debian | Android) | (Macos, Ios))
}

/// By the DHCP client's vendor class: Windows' (`MSFT 5.0`), Android's own client's
/// (`android-dhcp-<version>`), busybox's (`udhcp <version>`), and dhcpcd's, which names the kernel
/// (`dhcpcd-<version>:Linux-<release>:<machine>:<platform>`).
fn by_vendor_class(vendor_class: &str) -> Option<LikelyOs> {
    let class = vendor_class.trim().to_ascii_lowercase();
    if class.starts_with("msft") {
        Some(LikelyOs::Windows)
    } else if class.starts_with("android-dhcp") {
        Some(LikelyOs::Android)
    } else if class == "udhcp"
        || class.starts_with("udhcp ")
        || (class.starts_with("dhcpcd") && class.contains(":linux-"))
    {
        Some(LikelyOs::Linux)
    } else {
        None
    }
}

/// By a browser's User-Agent. ChromeOS's (`CrOS`) is left untold.
fn by_user_agent(user_agent: &str) -> Option<LikelyOs> {
    let has = |word: &str| user_agent.contains(word);
    if has("iPhone") || has("iPad") || has("iPod") {
        Some(LikelyOs::Ios)
    } else if has("Android") {
        Some(LikelyOs::Android)
    } else if has("Windows NT") {
        Some(LikelyOs::Windows)
    } else if has("CrOS") {
        None
    } else if has("Macintosh") || has("Mac OS X") {
        Some(LikelyOs::Macos)
    } else if has("Ubuntu") {
        Some(LikelyOs::Ubuntu)
    } else if has("Debian") {
        Some(LikelyOs::Debian)
    } else if has("Linux") || has("X11") {
        Some(LikelyOs::Linux)
    } else {
        None
    }
}

/// By the options the DHCP client asked for, and their order: Apple's systems ask for classless
/// routes second (121) and for the captive portal or proxy auto-discovery late (252), and a Mac for
/// LDAP (95) too; Windows asks for router discovery (31), NetBIOS (46) and its own classless routes
/// (249); Android's clients ask for the lease time and when to renew and rebind (51, 58, 59) after
/// a fixed few; ISC dhclient (Debian's and Ubuntu's `dhclient.conf`) has an order of its own, and
/// systemd's client and busybox's udhcpc ask in ascending order from the subnet mask, the router, DNS,
/// the hostname and the domain.
fn by_parameter_request_list(list: &[u8]) -> Option<LikelyOs> {
    let has = |code: u8| list.contains(&code);
    if list.starts_with(&[1, 121, 3, 6, 15]) && has(252) {
        Some(if has(95) { LikelyOs::Macos } else { LikelyOs::Ios })
    } else if has(31) && has(46) && has(249) {
        Some(LikelyOs::Windows)
    } else if list.starts_with(&[1, 33, 3, 6, 15, 28, 51, 58, 59])
        || list.starts_with(&[1, 3, 6, 15, 26, 28, 51, 58, 59])
    {
        Some(LikelyOs::Android)
    } else if list.starts_with(&[1, 28, 2, 3, 15, 6, 119, 12]) || sorted_from(list, &[1, 3, 6, 12, 15]) {
        Some(LikelyOs::Linux)
    } else {
        None
    }
}

/// Whether `list` begins with `start` and asks for every option in ascending order, as systemd's
/// client (networkd's and NetworkManager's) sorts what it asks for, and busybox's udhcpc keeps its
/// table's order.
fn sorted_from(list: &[u8], start: &[u8]) -> bool {
    list.starts_with(start) && list.windows(2).all(|pair| pair[0] < pair[1])
}

/// By the name a device gave for itself, where its system makes one up: Windows' `DESKTOP-` or
/// `LAPTOP-` and seven letters or digits, an Apple device's owner's name and its kind (`Alexs-iPhone`,
/// `Sams-MacBook-Pro`), an older Android's `android-` and hex digits, and a few systems' own names as
/// they install.
fn by_hostname(hostname: &str) -> Option<LikelyOs> {
    let name = hostname.trim().to_ascii_lowercase();
    let words: Vec<&str> = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let windows = name
        .strip_prefix("desktop-")
        .or_else(|| name.strip_prefix("laptop-"))
        .is_some_and(|rest| rest.len() == 7 && rest.chars().all(|c| c.is_ascii_alphanumeric()));
    let android = name
        .strip_prefix("android-")
        .is_some_and(|rest| rest.len() >= 8 && rest.chars().all(|c| c.is_ascii_hexdigit()));
    let word = |test: &dyn Fn(&str) -> bool| words.iter().any(|w| test(w));
    if windows {
        Some(LikelyOs::Windows)
    } else if android {
        Some(LikelyOs::Android)
    } else if word(&|w| w.starts_with("iphone") || w.starts_with("ipad") || w.starts_with("ipod")) {
        Some(LikelyOs::Ios)
    } else if word(&|w| w.starts_with("macbook") || w == "imac" || w == "macmini")
        || words.windows(2).any(|pair| pair == ["mac", "mini"])
    {
        Some(LikelyOs::Macos)
    } else {
        match name.as_str() {
            "raspberrypi" => Some(LikelyOs::Linux),
            "ubuntu" => Some(LikelyOs::Ubuntu),
            "debian" => Some(LikelyOs::Debian),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LikelyOs::*, *};

    fn by(
        vendor_class: Option<&str>,
        list: &[u8],
        hostname: Option<&str>,
        user_agent: Option<&str>,
    ) -> Option<LikelyOs> {
        guess(&Evidence { vendor_class, parameter_request_list: list, hostname, user_agent })
    }

    fn vendor_class(class: &str) -> Option<LikelyOs> {
        by(Some(class), &[], None, None)
    }

    fn list(list: &[u8]) -> Option<LikelyOs> {
        by(None, list, None, None)
    }

    fn hostname(name: &str) -> Option<LikelyOs> {
        by(None, &[], Some(name), None)
    }

    fn browser(user_agent: &str) -> Option<LikelyOs> {
        by(None, &[], None, Some(user_agent))
    }

    #[test]
    fn nothing_sent_tells_nothing() {
        assert_eq!(guess(&Evidence::default()), None);
    }

    #[test]
    fn the_vendor_class_tells_windows_android_and_the_linux_clients_that_name_themselves() {
        assert_eq!(vendor_class("MSFT 5.0"), Some(Windows));
        assert_eq!(vendor_class("android-dhcp-14"), Some(Android));
        assert_eq!(vendor_class("udhcp 1.37.0"), Some(Linux), "busybox, as the behaviour suite's client sends it");
        assert_eq!(vendor_class("dhcpcd-10.0.6:Linux-6.6.31:aarch64:BCM2835"), Some(Linux));
        assert_eq!(vendor_class("dhcpcd-10.0.6:NetBSD-10.0:amd64:x86"), None, "dhcpcd on another kernel");
        assert_eq!(vendor_class("Example-Camera-1.0"), None);
    }

    #[test]
    fn the_parameter_request_list_tells_windows_apple_android_and_linux_clients_by_what_they_ask_and_its_order() {
        assert_eq!(
            list(&[1, 3, 6, 15, 31, 33, 43, 44, 46, 47, 119, 121, 249, 252]),
            Some(Windows),
            "Windows 10 and 11"
        );
        assert_eq!(list(&[1, 15, 3, 6, 44, 46, 47, 31, 33, 121, 249, 43, 252]), Some(Windows), "Windows 7");
        assert_eq!(list(&[1, 121, 3, 6, 15, 119, 252, 95, 44, 46]), Some(Macos));
        assert_eq!(list(&[1, 121, 3, 6, 15, 108, 114, 119, 252, 95, 44, 46]), Some(Macos), "a later macOS");
        assert_eq!(list(&[1, 121, 3, 6, 15, 119, 252]), Some(Ios));
        assert_eq!(list(&[1, 121, 3, 6, 15, 108, 114, 119, 252]), Some(Ios), "a later iOS");
        assert_eq!(list(&[1, 33, 3, 6, 15, 28, 51, 58, 59]), Some(Android), "Android's dhcpcd, up to 9");
        assert_eq!(list(&[1, 3, 6, 15, 26, 28, 51, 58, 59, 43]), Some(Android), "Android's own client, from 10");
        assert_eq!(list(&[1, 28, 2, 3, 15, 6, 119, 12, 44, 47, 26, 121, 42]), Some(Linux), "ISC dhclient");
        assert_eq!(list(&[1, 3, 6, 12, 15, 28, 42]), Some(Linux), "busybox's udhcpc");
        assert_eq!(list(&[1, 3, 6, 12, 15, 33, 42, 114, 119, 120, 121]), Some(Linux), "systemd-networkd 255's, sorted");
        assert_eq!(list(&[1, 3, 6, 12, 15, 42, 33]), None, "out of order");
        assert_eq!(list(&[1, 3, 6]), None, "too common to tell");
        assert_eq!(list(&[]), None);
    }

    #[test]
    fn the_hostname_tells_the_names_systems_make_up() {
        assert_eq!(hostname("DESKTOP-4F2K9QZ"), Some(Windows));
        assert_eq!(hostname("LAPTOP-0A1B2C3"), Some(Windows));
        assert_eq!(hostname("desktop-in-the-hall"), None, "a name someone gave");
        assert_eq!(hostname("Alexs-iPhone"), Some(Ios));
        assert_eq!(hostname("iPad"), Some(Ios));
        assert_eq!(hostname("Sams-MacBook-Pro"), Some(Macos));
        assert_eq!(hostname("MacBookAir"), Some(Macos));
        assert_eq!(hostname("Example-iMac"), Some(Macos));
        assert_eq!(hostname("Mac-mini"), Some(Macos));
        assert_eq!(hostname("android-1a2b3c4d5e6f7a8b"), Some(Android));
        assert_eq!(hostname("android-tv"), None, "no hex digits");
        assert_eq!(hostname("raspberrypi"), Some(Linux));
        assert_eq!(hostname("ubuntu"), Some(Ubuntu));
        assert_eq!(hostname("debian"), Some(Debian));
        assert_eq!(hostname("tablet"), None);
    }

    #[test]
    fn a_browser_tells_its_system() {
        let windows = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
        let android = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
        let firefox_on_linux = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";
        let firefox_on_ubuntu = "Mozilla/5.0 (X11; Ubuntu; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0";
        let chromebook = "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

        assert_eq!(browser(windows), Some(Windows));
        assert_eq!(browser(mac), Some(Macos));
        assert_eq!(browser(iphone), Some(Ios));
        assert_eq!(browser(android), Some(Android));
        assert_eq!(browser(firefox_on_linux), Some(Linux));
        assert_eq!(browser(firefox_on_ubuntu), Some(Ubuntu));
        assert_eq!(browser(chromebook), None, "ChromeOS is left untold");
        assert_eq!(browser("curl/8.11.0"), None);
    }

    #[test]
    fn the_vendor_class_comes_first_then_the_browser_then_the_request_list_then_the_hostname() {
        let windows_list: &[u8] = &[1, 3, 6, 15, 31, 33, 43, 44, 46, 47, 119, 121, 249, 252];
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";

        assert_eq!(by(Some("android-dhcp-14"), windows_list, Some("DESKTOP-4F2K9QZ"), Some(mac)), Some(Android));
        assert_eq!(
            by(Some("Example-Camera-1.0"), windows_list, None, Some(mac)),
            Some(Macos),
            "a vendor class that tells nothing"
        );
        assert_eq!(by(None, windows_list, Some("Sams-MacBook-Pro"), None), Some(Windows));
        assert_eq!(by(None, &[1, 3, 6], Some("Sams-MacBook-Pro"), None), Some(Macos));
    }

    #[test]
    fn a_later_source_narrows_a_linux_down_to_its_distribution_or_android_and_a_mac_down_to_ios() {
        let ipad = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";
        let android_asking_for_a_desktop_page =
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

        assert_eq!(by(Some("udhcp 1.37.0"), &[], Some("ubuntu"), None), Some(Ubuntu));
        assert_eq!(
            by(None, &[1, 3, 6, 15, 26, 28, 51, 58, 59, 43], None, Some(android_asking_for_a_desktop_page)),
            Some(Android)
        );
        assert_eq!(by(None, &[1, 121, 3, 6, 15, 119, 252], None, Some(ipad)), Some(Ios), "Safari on an iPad says Mac");
        assert_eq!(by(Some("MSFT 5.0"), &[], Some("ubuntu"), None), Some(Windows), "no narrowing across families");
    }
}
