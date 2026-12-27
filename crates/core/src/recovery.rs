//! The recovery: regaining access with proof that someone is at the box (pure). See "Regaining
//! access" in `docs/design/first-boot.md`.
//!
//! An owner can lose access two ways: the admin password is forgotten, or the only trusted device is
//! lost while the password is still known. Both are met by one proof of presence, the factory
//! reset's: for a few minutes after the box boots, when one device alone is on its ports, that
//! device may do what the owner can do at the box itself.
//!
//! **The rule** ([`alone`]) holds while all of these do:
//!
//! - the admin password exists: before it, anyone may take setup over, so there is nothing to
//!   regain;
//! - the box booted less than [`BOOTED_WITHIN`] ago, by the HAL's clock since boot, which no jump
//!   moves;
//! - the HAL has listened on every port for [`LISTENED_FOR`] at least, and has heard one hardware
//!   address on them and no other, the box's own aside: no other device, and no switch talking to
//!   other switches. That device is on a wired port: one on the box's own Wi-Fi counts as an
//!   address heard, and is admitted only on the setup Wi-Fi below;
//! - no port has an upstream lease: no modem, no other router.
//!
//! Then that one device is **admitted**: it may sign in whatever its access group, and from Activate
//! on the reachability area lets it reach the appliance's management while the rule holds
//! ([`crate::derive::reachability`]), and nothing more: no internet, no other device. Signing in on
//! it with the admin password moves it into Home (the recovery sign-in), and it may factory reset the
//! box without the password (the last resort, for a password that is gone too).
//!
//! Nothing the HAL heard is ever taken out until the HAL starts again, so once a second address is
//! heard the recovery stays closed until the box boots again: unplugging the other device doesn't
//! open it. An unmanaged switch with that one device behind it can't be told from a cable, and that
//! is accepted: someone who can unplug everything and power-cycle the box could reinstall it anyway.
//!
//! **A box with one port** whose port is the internet has no port to put a computer in, and its
//! household is on its own Wi-Fi. So, started with nothing in its port, it brings its setup Wi-Fi
//! back ([`on_setup_wifi`]): activated, with its one port the WAN, it serves the setup Wi-Fi in place
//! of the household Wi-Fi while that port has told of no link since the HAL connected, and the rest
//! of the rule holds, with nobody heard but at most one device on the Wi-Fi. That device is the one
//! admitted, by the rule above. It ends as the rule does, and the moment the port gets a link: the
//! household Wi-Fi is back, and the recovery stays closed until the box starts again. Any other box
//! recovers on a cable, and so does this one while its port is served (before Activate, or
//! activated with no WAN, #488). The last resort on it is its card, flashed again.
//!
//! The HAL only reports facts (how long since boot, every address it heard and where, what each
//! port runs at), as it does the internet check; the rule, and its times, are the core's.

use jiff::{SignedDuration, Timestamp};
use wrenway_hal::HeardAddress;

use crate::{observations::Ports, state::State};

/// How soon after the box boots the recovery may open: ten minutes.
pub const BOOTED_WITHIN: SignedDuration = SignedDuration::from_mins(10);

/// How long the HAL must have listened, having heard one device and no other: a minute, time for a
/// managed switch to send LLDP twice at its default 30 seconds, and spanning tree many times.
pub const LISTENED_FOR: SignedDuration = SignedDuration::from_secs(60);

/// What the core keeps of what the HAL heard on the box's ports: live state, in [`Ports`], afresh
/// with each HAL connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hearing {
    /// How long after boot the core first heard the connected HAL's report: the HAL has listened at
    /// least since then. Counting from the core's first report, not the HAL's start, can only make
    /// the wait longer, never shorter: a core that restarts waits its minute again.
    pub since: SignedDuration,
    /// Every hardware address the HAL heard, lowercase, with the port it was last heard on.
    pub addresses: Vec<HeardAddress>,
}

impl Hearing {
    /// What the HAL reported, first heard `since` after boot.
    pub fn new(since: SignedDuration, addresses: Vec<HeardAddress>) -> Self {
        let addresses = addresses
            .into_iter()
            .map(|a| HeardAddress { hardware_address: a.hardware_address.to_ascii_lowercase(), ..a })
            .collect();
        Hearing { since, addresses }
    }
}

/// The hardware address the recovery admits now, `since_boot` after the box booted, when the rule
/// holds (see the module's docs): the one device heard, on a port, or on the box's own Wi-Fi while
/// that is the setup Wi-Fi brought back ([`on_setup_wifi`]). `None` otherwise, and while nobody can
/// tell how long ago the box booted.
pub fn alone(state: &State, ports: &Ports, since_boot: Option<SignedDuration>) -> Option<String> {
    let (hearing, since_boot) = (ports.hearing.as_ref()?, since_boot?);
    let listened = since_boot - hearing.since >= LISTENED_FOR;
    if !state.password_saved() || since_boot >= BOOTED_WITHIN || !listened || !ports.leases.is_empty() {
        return None;
    }
    match hearing.addresses.as_slice() {
        [only] if only.port.is_some() || on_setup_wifi(state, ports, Some(since_boot)) => {
            Some(only.hardware_address.clone())
        }
        _ => None,
    }
}

/// Whether the box serves its setup Wi-Fi in place of the household Wi-Fi now, `since_boot` after it
/// booted, for the recovery of a box with one port (see the module's docs): activated, its one port
/// the WAN, which has told of no link since the HAL connected ([`Ports::never_linked`]) and has no
/// lease, less than [`BOOTED_WITHIN`] after boot, with the admin password saved, and nobody heard but
/// at most one device on the Wi-Fi. `false` otherwise, and while nobody can tell how long ago the box
/// booted, or what the HAL heard.
pub fn on_setup_wifi(state: &State, ports: &Ports, since_boot: Option<SignedDuration>) -> bool {
    let (Some(hearing), Some(since_boot), [port]) = (ports.hearing.as_ref(), since_boot, ports.all.as_slice()) else {
        return false;
    };
    let heard = hearing.addresses.as_slice();
    state.activated
        && state.password_saved()
        && state.wan_port == Some(*port)
        && since_boot < BOOTED_WITHIN
        && ports.leases.is_empty()
        && ports.never_linked(*port)
        && heard.len() <= 1
        && heard.iter().all(|address| address.port.is_none())
}

/// When [`alone`] or [`on_setup_wifi`] may next change with time alone, by the HAL's clock: once the
/// HAL has listened for [`LISTENED_FOR`], and once the box has been up for [`BOOTED_WITHIN`],
/// whichever comes first after `now`, the clock reading that said `since_boot`. `None` when neither
/// can change anything: the recovery is closed for good until the box boots again (two addresses
/// heard, the ten minutes up), or it can't open yet for a reason time doesn't change (no admin
/// password, a lease upstream, nobody heard yet: the first one heard is an observation that works
/// everything out again). A box that serves its setup Wi-Fi for the recovery stops when the ten
/// minutes are up, whether anyone was heard or not.
pub fn next_change(
    state: &State,
    ports: &Ports,
    now: Option<Timestamp>,
    since_boot: Option<SignedDuration>,
) -> Option<Timestamp> {
    let (hearing, now, since_boot) = (ports.hearing.as_ref()?, now?, since_boot?);
    if !state.password_saved() || since_boot >= BOOTED_WITHIN || !ports.leases.is_empty() {
        return None;
    }
    // With nobody heard yet, the next one heard is an observation of its own, which works it all out
    // again: time alone changes nothing then, but the setup Wi-Fi's end. With two, nothing ever will.
    let listened = (hearing.addresses.len() == 1).then_some(hearing.since + LISTENED_FOR);
    let over = (listened.is_some() || on_setup_wifi(state, ports, Some(since_boot))).then_some(BOOTED_WITHIN);
    [listened, over].into_iter().flatten().filter(|at| *at > since_boot).map(|at| now + (at - since_boot)).min()
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{PortSpeed, Time, UpstreamLease};

    use super::*;
    use crate::state::{Account, AccountId, Role};

    const LAPTOP: &str = "02:00:00:00:00:01";

    fn secs(s: i64) -> SignedDuration {
        SignedDuration::from_secs(s)
    }

    fn with_password() -> State {
        let root = Account { role: Role::Owner, password_hash: "$argon2id$v=19$not-a-real-hash".into() };
        State { accounts: [(AccountId::root(), root)].into(), ..State::default() }
    }

    /// A box whose HAL reported, `since` after boot, these addresses, each on port 2.
    fn heard(since: i64, addresses: &[&str]) -> Ports {
        let addresses = addresses.iter().map(|a| HeardAddress::on_port(*a, 2)).collect();
        Ports { all: vec![1, 2, 3, 4], hearing: Some(Hearing::new(secs(since), addresses)), ..Ports::default() }
    }

    fn at(time: &str) -> Timestamp {
        time.parse().unwrap()
    }

    const PHONE: &str = "02:00:00:00:00:05";

    /// What port 1 runs at: `speed_mbps`, on a NIC that tells its speeds.
    fn running(speed_mbps: Option<u32>) -> PortSpeed {
        PortSpeed { port: 1, speed_mbps, advertised_mbps: vec![1000, 100, 10], partner_mbps: vec![] }
    }

    /// An activated box with one port, the WAN, and the admin password.
    fn activated_on_one_port() -> State {
        State { activated: true, wan_port: Some(1), ..with_password() }
    }

    /// A box with one port, which has told of no link since its HAL connected, and whose HAL
    /// reported, `since` after boot, these addresses, each on the box's own Wi-Fi.
    fn on_wifi(since: i64, addresses: &[&str]) -> Ports {
        let addresses = addresses.iter().map(|a| HeardAddress::on_wifi(*a)).collect();
        let mut ports = Ports { all: vec![1], hearing: Some(Hearing::new(secs(since), addresses)), ..Ports::default() };
        ports.runs_at(running(None));
        ports
    }

    fn a_lease() -> UpstreamLease {
        UpstreamLease {
            address: "198.51.100.101".into(),
            gateway: Some("198.51.100.1".into()),
            obtained: Time(at("2030-01-01T00:00:00Z")),
            internet: false,
            reached_internet: None,
            server_hardware_address: None,
        }
    }

    #[test]
    fn one_device_heard_for_a_minute_within_ten_minutes_of_boot_is_admitted() {
        let ports = heard(5, &[LAPTOP]);

        assert_eq!(alone(&with_password(), &ports, Some(secs(65))).as_deref(), Some(LAPTOP));
        assert_eq!(alone(&with_password(), &ports, Some(secs(599))).as_deref(), Some(LAPTOP));
    }

    #[test]
    fn not_before_the_hal_has_listened_for_a_minute_nor_from_ten_minutes_after_boot_on() {
        let ports = heard(5, &[LAPTOP]);

        assert_eq!(alone(&with_password(), &ports, Some(secs(64))), None, "59 seconds of listening");
        assert_eq!(alone(&with_password(), &ports, Some(secs(600))), None, "ten minutes up");
    }

    #[test]
    fn a_second_address_nobody_and_a_hal_that_reported_nothing_admit_nobody() {
        let state = with_password();

        assert_eq!(alone(&state, &heard(5, &[LAPTOP, "02:00:00:00:00:02"]), Some(secs(120))), None);
        assert_eq!(alone(&state, &heard(5, &[]), Some(secs(120))), None);
        assert_eq!(alone(&state, &Ports::default(), Some(secs(120))), None, "a HAL that isn't listening");
    }

    #[test]
    fn a_lease_upstream_no_admin_password_or_no_clock_admit_nobody() {
        let mut ports = heard(5, &[LAPTOP]);
        assert_eq!(alone(&State::default(), &ports, Some(secs(120))), None, "no password: nothing to regain");
        assert_eq!(alone(&with_password(), &ports, None), None, "nobody can tell when the box booted");
        ports.leases.insert(1, a_lease());
        assert_eq!(alone(&with_password(), &ports, Some(secs(120))), None, "a modem on port 1");
    }

    #[test]
    fn hardware_addresses_are_compared_lowercase_whatever_case_the_hal_wrote() {
        assert_eq!(
            alone(&with_password(), &heard(0, &["02:00:00:00:00:AB"]), Some(secs(60))).as_deref(),
            Some("02:00:00:00:00:ab")
        );
    }

    #[test]
    fn it_may_next_change_once_the_minute_of_listening_is_up_and_then_when_the_ten_minutes_are() {
        let noon = at("2030-01-07T12:00:00Z");
        let next = |ports: &Ports, since_boot| next_change(&with_password(), ports, Some(noon), Some(secs(since_boot)));
        let laptop = heard(30, &[LAPTOP]);

        assert_eq!(next(&laptop, 40), Some(at("2030-01-07T12:00:50Z")), "the minute is up 90 s after boot");
        assert_eq!(next(&heard(30, &[]), 40), None, "nobody heard yet: whoever comes is heard, which wakes the core");
        assert_eq!(next(&laptop, 90), Some(at("2030-01-07T12:08:30Z")), "then the ten minutes");
        assert_eq!(next(&laptop, 600), None, "over for good");
        assert_eq!(next(&heard(30, &[LAPTOP, "02:00:00:00:00:02"]), 40), None, "two heard: closed for good");
        assert_eq!(next_change(&State::default(), &laptop, Some(noon), Some(secs(40))), None, "no password");
        assert_eq!(next_change(&with_password(), &Ports::default(), Some(noon), Some(secs(40))), None);
    }

    // ---- a box with one port: its setup Wi-Fi comes back ----

    #[test]
    fn a_box_with_one_port_started_with_nothing_in_it_serves_its_setup_wifi_and_admits_the_one_device_on_it() {
        let state = activated_on_one_port();

        let nobody = on_wifi(5, &[]);
        assert!(on_setup_wifi(&state, &nobody, Some(secs(6))), "from the start, for whoever comes");
        assert_eq!(alone(&state, &nobody, Some(secs(120))), None);

        let phone = on_wifi(5, &[PHONE]);
        assert!(on_setup_wifi(&state, &phone, Some(secs(64))));
        assert_eq!(alone(&state, &phone, Some(secs(64))), None, "59 seconds of listening");
        assert_eq!(alone(&state, &phone, Some(secs(65))).as_deref(), Some(PHONE));
        assert_eq!(alone(&state, &phone, Some(secs(599))).as_deref(), Some(PHONE));
    }

    #[test]
    fn the_setup_wifi_goes_when_the_ten_minutes_are_up_or_a_second_device_is_heard() {
        let state = activated_on_one_port();

        let phone = on_wifi(5, &[PHONE]);
        assert!(!on_setup_wifi(&state, &phone, Some(secs(600))), "ten minutes up");
        assert_eq!(alone(&state, &phone, Some(secs(600))), None);

        let two = on_wifi(5, &[PHONE, "02:00:00:00:00:06"]);
        assert!(!on_setup_wifi(&state, &two, Some(secs(120))), "a second device on the Wi-Fi");
        assert_eq!(alone(&state, &two, Some(secs(120))), None);

        assert!(!on_setup_wifi(&state, &phone, None), "nobody can tell when the box booted");
        let deaf = Ports { hearing: None, ..phone };
        assert!(!on_setup_wifi(&state, &deaf, Some(secs(120))), "a HAL that isn't listening");
    }

    #[test]
    fn the_setup_wifi_goes_for_good_the_moment_the_port_gets_a_link() {
        let state = activated_on_one_port();
        let mut ports = on_wifi(5, &[PHONE]);

        ports.runs_at(running(Some(1000)));
        assert!(!on_setup_wifi(&state, &ports, Some(secs(120))), "the cable is in");
        assert_eq!(alone(&state, &ports, Some(secs(120))), None, "and the phone is on the household Wi-Fi");

        ports.runs_at(running(None));
        assert!(!on_setup_wifi(&state, &ports, Some(secs(130))), "pulled again: closed until the box starts again");
        assert_eq!(alone(&state, &ports, Some(secs(130))), None);
    }

    #[test]
    fn a_lease_or_anyone_heard_on_the_port_keeps_the_setup_wifi_away() {
        let state = activated_on_one_port();

        let mut leased = on_wifi(5, &[]);
        leased.leases.insert(1, a_lease());
        assert!(!on_setup_wifi(&state, &leased, Some(secs(120))), "the modem answered");

        let mut cabled = on_wifi(5, &[]);
        cabled.hearing = Some(Hearing::new(secs(5), vec![HeardAddress::on_port(LAPTOP, 1)]));
        assert!(!on_setup_wifi(&state, &cabled, Some(secs(120))), "something was heard in the port");
    }

    #[test]
    fn only_a_port_that_tells_it_has_no_link_brings_the_setup_wifi_back() {
        let state = activated_on_one_port();

        let unreported = Ports { speeds: Default::default(), ..on_wifi(5, &[PHONE]) };
        assert!(!on_setup_wifi(&state, &unreported, Some(secs(120))), "the HAL said nothing of the port yet");

        let mut silent = on_wifi(5, &[PHONE]);
        silent.runs_at(PortSpeed { port: 1, ..PortSpeed::default() });
        assert!(!on_setup_wifi(&state, &silent, Some(secs(120))), "a NIC that tells nothing can't say it has no link");
        assert_eq!(alone(&state, &silent, Some(secs(120))), None);
    }

    #[test]
    fn before_activate_with_no_wan_or_without_the_password_the_box_with_one_port_recovers_on_a_cable_only() {
        let phone = on_wifi(5, &[PHONE]);
        let mut laptop = on_wifi(5, &[]);
        laptop.hearing = Some(Hearing::new(secs(5), vec![HeardAddress::on_port(LAPTOP, 1)]));
        laptop.runs_at(running(Some(1000)));
        let before_activate = State { activated: false, wan_port: None, ..with_password() };
        let no_wan = State { wan_port: None, ..activated_on_one_port() };
        let no_password = State { activated: true, wan_port: Some(1), ..State::default() };

        for state in [&before_activate, &no_wan, &no_password] {
            assert!(!on_setup_wifi(state, &phone, Some(secs(120))));
            assert_eq!(alone(state, &phone, Some(secs(120))), None, "a device on the Wi-Fi isn't admitted");
        }
        for state in [&before_activate, &no_wan] {
            assert_eq!(alone(state, &laptop, Some(secs(120))).as_deref(), Some(LAPTOP), "one in its port is");
        }
    }

    #[test]
    fn a_box_with_several_ports_never_brings_its_setup_wifi_back_and_admits_nobody_on_its_wifi() {
        let state = State { activated: true, wan_port: Some(1), ..with_password() };
        let mut phone = Ports { all: vec![1, 2, 3, 4], ..on_wifi(5, &[PHONE]) };
        for port in 1..=4 {
            phone.runs_at(PortSpeed { port, ..running(None) });
        }

        assert!(!on_setup_wifi(&state, &phone, Some(secs(120))));
        assert_eq!(alone(&state, &phone, Some(secs(120))), None, "alone, but on the Wi-Fi");

        // One on the Wi-Fi is an address heard: it closes the recovery to the laptop on a cable.
        let mut both = heard(5, &[LAPTOP]);
        assert_eq!(alone(&state, &both, Some(secs(120))).as_deref(), Some(LAPTOP));
        both.hearing.as_mut().unwrap().addresses.push(HeardAddress::on_wifi(PHONE));
        assert_eq!(alone(&state, &both, Some(secs(120))), None);
    }

    #[test]
    fn a_box_that_serves_its_setup_wifi_is_woken_when_the_ten_minutes_are_up_whether_anyone_came_or_not() {
        let noon = at("2030-01-07T12:00:00Z");
        let state = activated_on_one_port();
        let next = |ports: &Ports, since_boot| next_change(&state, ports, Some(noon), Some(secs(since_boot)));

        assert_eq!(
            next(&on_wifi(30, &[]), 40),
            Some(at("2030-01-07T12:09:20Z")),
            "nobody came: the household's is back"
        );
        assert_eq!(next(&on_wifi(30, &[PHONE]), 40), Some(at("2030-01-07T12:00:50Z")), "the phone's minute first");
        assert_eq!(next(&on_wifi(30, &[PHONE]), 90), Some(at("2030-01-07T12:08:30Z")));
        assert_eq!(next(&on_wifi(30, &[PHONE, "02:00:00:00:00:06"]), 40), None, "two heard: closed for good");
        let mut cabled = on_wifi(30, &[]);
        cabled.runs_at(running(Some(1000)));
        assert_eq!(next(&cabled, 40), None, "the cable is in: nothing to wait for");
    }
}
