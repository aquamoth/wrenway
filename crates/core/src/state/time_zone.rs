use jiff::tz::TimeZone;

use super::State;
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

/// Whether `name` can be the appliance's time zone: a name in the IANA time zone database, such as
/// `America/New_York` or `UTC`, as a browser names its own.
pub fn check_time_zone(name: &str) -> Result<(), Refusal> {
    TimeZone::get(name)
        .map(|_| ())
        .map_err(|_| Refusal::invalid("unknown_time_zone", format!("{name:?} isn't a time zone the appliance knows.")))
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

        let refusal = check_time_zone("Atlantis/Lost").unwrap_err();
        assert_eq!(refusal.code(), "unknown_time_zone");
        assert_eq!(refusal.message(), "\"Atlantis/Lost\" isn't a time zone the appliance knows.");
    }
}
