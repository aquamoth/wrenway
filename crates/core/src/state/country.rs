//! The country the box is in, which the box's own radio follows the rules of (#274): the countries
//! there are, by their ISO 3166-1 codes, and the one a time zone suggests.

use std::sync::LazyLock;

use serde::Serialize;

use crate::refusal::Refusal;

/// A country the owner can say the box is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Country {
    /// Its ISO 3166-1 code: two capital letters.
    #[schema(example = "NZ")]
    pub code: &'static str,
    /// Its name, in English.
    #[schema(example = "New Zealand")]
    pub name: &'static str,
}

/// Every country, by its code, from the tz database's `iso3166.tab`.
static COUNTRIES: LazyLock<Vec<Country>> = LazyLock::new(|| {
    let mut countries: Vec<Country> =
        rows(include_str!("countries.tab")).map(|(code, name)| Country { code, name }).collect();
    countries.sort_by_key(|c| c.name);
    countries
});

/// The lines of a table with a tab between its two columns, past its comments.
fn rows(table: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
    table.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('\t'))
}

/// Every country there is, by name.
pub fn countries() -> &'static [Country] {
    &COUNTRIES
}

/// The name of the country `code`, or the code itself for one there is none of.
pub fn country_name(code: &str) -> String {
    COUNTRIES.iter().find(|c| c.code == code).map_or_else(|| code.to_string(), |c| c.name.to_string())
}

/// Whether `code` can be the box's country: an ISO 3166-1 code, such as `NZ`.
pub fn check_country(code: &str) -> Result<(), Refusal> {
    match COUNTRIES.iter().any(|c| c.code == code) {
        true => Ok(()),
        false => Err(Refusal::invalid("unknown_country", format!("{code:?} isn't a country the appliance knows."))),
    }
}

/// The country the time zone `name` is in, as a browser names it (`Europe/Paris`, or an older name
/// such as `Asia/Calcutta`), from the tz database's `zone.tab`; none for a zone of no country, such
/// as `UTC`.
pub fn suggested_country(time_zone: &str) -> Option<&'static str> {
    rows(include_str!("time_zones.tab")).find(|(zone, _)| *zone == time_zone).map(|(_, code)| code)
}

/// The time zones there are in a country, by the same names.
pub(super) fn time_zones() -> impl Iterator<Item = &'static str> {
    rows(include_str!("time_zones.tab")).map(|(zone, _)| zone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_country_has_a_code_of_two_capital_letters_and_a_name() {
        assert!(countries().len() > 240);
        for country in countries() {
            assert!(country.code.len() == 2 && country.code.bytes().all(|b| b.is_ascii_uppercase()), "{country:?}");
            assert!(!country.name.is_empty());
        }
        assert_eq!(country_name("NZ"), "New Zealand");
        assert_eq!(country_name("CL"), "Chile");
    }

    #[test]
    fn only_a_country_the_appliance_knows_can_be_the_boxs() {
        assert_eq!(check_country("KE"), Ok(()));
        for code in ["ke", "XX", "NZL", ""] {
            let refusal = check_country(code).unwrap_err();
            assert_eq!(refusal.code(), "unknown_country");
        }
        assert_eq!(check_country("XX").unwrap_err().message(), "\"XX\" isn't a country the appliance knows.");
    }

    #[test]
    fn a_time_zone_suggests_the_country_it_is_in_and_one_of_no_country_none() {
        assert_eq!(suggested_country("Pacific/Auckland"), Some("NZ"));
        assert_eq!(suggested_country("America/Santiago"), Some("CL"));
        assert_eq!(suggested_country("Africa/Nairobi"), Some("KE"));
        assert_eq!(suggested_country("America/Argentina/Buenos_Aires"), Some("AR"));
        // The older names some browsers report.
        assert_eq!(suggested_country("Asia/Calcutta"), Some("IN"));
        assert_eq!(suggested_country("America/Buenos_Aires"), Some("AR"));
        for none in ["UTC", "Etc/GMT+3", "Atlantis/Lost", ""] {
            assert_eq!(suggested_country(none), None, "{none}");
        }
    }

    #[test]
    fn every_time_zone_suggests_a_country_there_is() {
        for (zone, code) in rows(include_str!("time_zones.tab")) {
            assert_eq!(check_country(code), Ok(()), "{zone}");
        }
    }
}
