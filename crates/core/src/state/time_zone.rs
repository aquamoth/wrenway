use std::{collections::HashSet, sync::LazyLock};

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use super::{State, country};
use crate::refusal::Refusal;

impl State {
    /// The appliance's time zone: the one saved with the admin password, or UTC until then. The box
    /// runs on UTC; schedules and the daily view are worked out in this zone, so "21:00" is 21:00 on
    /// the clocks at home. A saved name that the time zone database no longer knows is told in UTC,
    /// with a warning, rather than stopping anything.
    pub fn time_zone(&self) -> TimeZone {
        let Some(name) = &self.time_zone else { return TimeZone::UTC };
        TimeZone::get(name).unwrap_or_else(|e| {
            tracing::warn!(
                "the saved time zone {name:?} isn't in the time zone database ({e}); telling the time in UTC"
            );
            TimeZone::UTC
        })
    }
}

/// What people set for the time of day: the time zone the clocks at home are in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TimeZoneSpec {
    /// Its IANA name. Null while none is known: the appliance then tells the time in UTC.
    #[schema(example = "America/New_York")]
    pub name: Option<String>,
}

/// A change to it, as a client writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TimeZoneSpecPatch {
    /// Its IANA name, one the appliance knows (refused with `unknown_time_zone` otherwise).
    #[schema(example = "America/New_York")]
    pub name: String,
}

impl State {
    /// The time zone as clients see it: none while none was saved, or one saved isn't in the time zone
    /// database any more.
    pub fn time_zone_spec(&self) -> TimeZoneSpec {
        TimeZoneSpec { name: self.time_zone.clone().filter(|name| check_time_zone(name).is_ok()) }
    }
}

/// The time zones the owner may choose from, by name: those of a place, of the time zone database this
/// box has, and UTC.
pub fn time_zones() -> &'static [String] {
    static ZONES: LazyLock<Vec<String>> = LazyLock::new(|| {
        let known: HashSet<String> = jiff::tz::db().available().map(|name| name.to_string()).collect();
        let mut zones: Vec<String> =
            country::time_zones().filter(|zone| known.contains(*zone)).map(String::from).collect();
        zones.push("UTC".into());
        zones.sort_unstable();
        zones
    });
    &ZONES
}

/// Whether `name` can be the appliance's time zone: a name in the IANA time zone database, such as
/// `America/New_York` or `UTC`, as a browser names its own. `Etc/Unknown`, which one says that can't tell,
/// is none.
pub fn check_time_zone(name: &str) -> Result<(), Refusal> {
    TimeZone::get(name).ok().filter(|zone| !zone.is_unknown()).map(|_| ()).ok_or_else(|| {
        Refusal::invalid("unknown_time_zone", format!("{name:?} isn't a time zone the appliance knows."))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_appliance_tells_the_time_in_utc_until_a_time_zone_is_saved() {
        assert_eq!(State::default().time_zone(), TimeZone::UTC);
    }

    #[test]
    fn the_appliance_tells_the_time_in_the_saved_time_zone() {
        let state = State { time_zone: Some("America/New_York".into()), ..State::default() };

        assert_eq!(state.time_zone().iana_name(), Some("America/New_York"));
    }

    #[test]
    fn a_saved_time_zone_the_database_no_longer_knows_is_told_in_utc() {
        let state = State { time_zone: Some("Atlantis/Lost".into()), ..State::default() };

        assert_eq!(state.time_zone(), TimeZone::UTC);
    }

    #[test]
    fn only_a_time_zone_the_database_knows_can_be_saved() {
        assert_eq!(check_time_zone("Europe/Paris"), Ok(()));
        assert_eq!(check_time_zone("UTC"), Ok(()));

        assert_eq!(check_time_zone("Etc/Unknown").unwrap_err().code(), "unknown_time_zone");
        let refusal = check_time_zone("Atlantis/Lost").unwrap_err();
        assert_eq!(refusal.code(), "unknown_time_zone");
        assert_eq!(refusal.message(), "\"Atlantis/Lost\" isn't a time zone the appliance knows.");
    }

    #[test]
    fn a_time_zone_is_known_once_one_the_database_has_is_saved() {
        let known = |saved: Option<&str>| {
            State { time_zone: saved.map(String::from), ..State::default() }.time_zone_spec().name
        };

        assert_eq!(known(None), None);
        assert_eq!(known(Some("Atlantis/Lost")), None);
        assert_eq!(known(Some("Europe/Paris")), Some("Europe/Paris".into()));
    }

    #[test]
    fn each_time_zone_there_is_to_choose_can_be_saved() {
        let zones = time_zones();

        assert!(zones.len() > 400, "{}", zones.len());
        assert!(zones.is_sorted());
        for name in ["America/New_York", "Asia/Kolkata", "Europe/Paris", "UTC"] {
            assert!(zones.iter().any(|zone| zone == name), "{name}");
        }
        for zone in zones {
            assert_eq!(check_time_zone(zone), Ok(()), "{zone}");
        }
    }
}
