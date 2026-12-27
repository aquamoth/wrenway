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
//!   address heard, and is never admitted;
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
//! **Nobody on the box's own Wi-Fi is ever admitted**: being in radio range proves nothing. So an
//! activated box with one port, the internet's, has no recovery: its card is flashed again, and its
//! saved configuration restored at first boot (#486).
//!
//! The HAL only reports facts (how long since boot, every address it heard and where), as it does the
//! internet check; the rule, and its times, are the core's.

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
/// holds (see the module's docs): the one device heard, on a port. `None` otherwise, and while nobody
/// can tell how long ago the box booted.
pub fn alone(state: &State, ports: &Ports, since_boot: Option<SignedDuration>) -> Option<String> {
    let (hearing, since_boot) = (ports.hearing.as_ref()?, since_boot?);
    let listened = since_boot - hearing.since >= LISTENED_FOR;
    if !state.password_saved() || since_boot >= BOOTED_WITHIN || !listened || !ports.leases.is_empty() {
        return None;
    }
    match hearing.addresses.as_slice() {
        [only] if only.port.is_some() => Some(only.hardware_address.clone()),
        _ => None,
    }
}

/// When [`alone`] may next change with time alone, by the HAL's clock: once the HAL has listened for
/// [`LISTENED_FOR`], and once the box has been up for [`BOOTED_WITHIN`], whichever comes first after
/// `now`, the clock reading that said `since_boot`. `None` when neither can change anything: the
/// recovery is closed for good until the box boots again (two addresses heard, the ten minutes up),
/// or it can't open yet for a reason time doesn't change (no admin password, a lease upstream, nobody
/// heard yet: the first one heard is an observation that works everything out again).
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
    // again: time alone changes nothing then. With two, nothing ever will.
    if hearing.addresses.len() != 1 {
        return None;
    }
    [hearing.since + LISTENED_FOR, BOOTED_WITHIN]
        .into_iter()
        .find(|at| *at > since_boot)
        .map(|at| now + (at - since_boot))
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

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

    /// A box with these `ports`, whose HAL reported, `since` after boot, these addresses, each on the
    /// box's own Wi-Fi.
    fn on_wifi(ports: &[u32], since: i64, addresses: &[&str]) -> Ports {
        let addresses = addresses.iter().map(|a| HeardAddress::on_wifi(*a)).collect();
        Ports { all: ports.to_vec(), hearing: Some(Hearing::new(secs(since), addresses)), ..Ports::default() }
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

    #[test]
    fn a_device_alone_on_the_boxs_own_wifi_is_never_admitted_on_any_box_before_activate_or_after() {
        let states = [
            with_password(),
            State { activated: true, ..with_password() },
            State { activated: true, wan_port: Some(1), ..with_password() },
        ];

        for state in &states {
            for ports in [&[1][..], &[1, 2, 3, 4]] {
                for since_boot in [65, 120, 599] {
                    assert_eq!(alone(state, &on_wifi(ports, 5, &[PHONE]), Some(secs(since_boot))), None);
                }
            }
        }
    }

    #[test]
    fn a_device_on_the_boxs_own_wifi_closes_the_recovery_to_the_one_on_a_cable() {
        let state = State { activated: true, wan_port: Some(1), ..with_password() };
        let mut both = heard(5, &[LAPTOP]);
        assert_eq!(alone(&state, &both, Some(secs(120))).as_deref(), Some(LAPTOP));

        both.hearing.as_mut().unwrap().addresses.push(HeardAddress::on_wifi(PHONE));

        assert_eq!(alone(&state, &both, Some(secs(120))), None);
    }
}
