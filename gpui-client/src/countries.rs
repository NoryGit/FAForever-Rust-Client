//! Country names in the interface language, as the web's `countryName` and
//! `countryLabel` (`ui/src/shared/countryFlags.ts`). The web asks the
//! browser; here the names come from a table generated from the same ICU data
//! by `scripts/generate-country-names.mjs`.

mod names;

use gpui_kit::SharedString;
use names::{COUNTRY_NAMES, COUNTRY_ORDER};

/// The table's languages, in its column order.
const LANGUAGES: [&str; 6] = ["en", "de", "es", "fr", "pl", "ru"];

/// The country's name in the interface language, or `None` where the code
/// names no country. `A1` and `A2` are GeoIP's anonymous proxy and satellite
/// provider, not places.
pub fn country_name(country: &str) -> Option<&'static str> {
    country_name_in(country, crate::i18n::language())
}

/// What to call a country beside or over its flag: its name where there is
/// one, and otherwise the bare code. A known country borrows its name from the
/// table rather than copying it.
pub fn country_label(country: &str) -> SharedString {
    match country_name(country) {
        Some(name) => SharedString::new_static(name),
        None => country.trim().to_uppercase().into(),
    }
}

/// Sort country codes by their names in the interface language, as the web's
/// Country filter does with `localeCompare`. Codes with no name follow, by code.
pub fn sort_by_name(codes: &mut [String]) {
    sort_by_name_in(codes, crate::i18n::language());
}

fn sort_by_name_in(codes: &mut [String], language: &str) {
    let column = column(language);
    codes.sort_by_cached_key(|code| {
        let place = row(code).map(|row| COUNTRY_ORDER[column][row]);
        (place.is_none(), place, code.trim().to_ascii_uppercase())
    });
}

fn column(language: &str) -> usize {
    LANGUAGES
        .iter()
        .position(|known| *known == language)
        .unwrap_or(0)
}

/// The code's row in the table, found without allocating: flags are drawn by
/// the hundred. `A1` and `A2` (GeoIP's proxy and satellite) contain a digit,
/// so they never match.
fn row(country: &str) -> Option<usize> {
    let [first, second] = *country.trim().as_bytes() else {
        return None;
    };
    if !first.is_ascii_alphabetic() || !second.is_ascii_alphabetic() {
        return None;
    }
    let code = [first.to_ascii_uppercase(), second.to_ascii_uppercase()];
    COUNTRY_NAMES
        .binary_search_by(|(known, _)| known.as_bytes().cmp(&code[..]))
        .ok()
}

fn country_name_in(country: &str, language: &str) -> Option<&'static str> {
    row(country).map(|row| COUNTRY_NAMES[row].1[column(language)])
}

#[cfg(test)]
mod tests {
    use super::{country_name_in, sort_by_name_in, COUNTRY_NAMES, COUNTRY_ORDER, LANGUAGES};

    #[test]
    fn names_countries_in_each_language() {
        let germany: Vec<_> = LANGUAGES
            .iter()
            .map(|language| country_name_in("de", language).unwrap())
            .collect();
        assert_eq!(
            germany,
            [
                "Germany",
                "Deutschland",
                "Alemania",
                "Allemagne",
                "Niemcy",
                "Германия"
            ]
        );
        assert_eq!(country_name_in(" us ", "en"), Some("United States"));
        // An unknown interface language reads English, as the catalogues do.
        assert_eq!(country_name_in("FR", "xx"), Some("France"));
    }

    #[test]
    fn codes_that_name_no_country_have_no_name() {
        for code in ["", "X", "USA", "12", "A1", "a2", "ZZ"] {
            assert_eq!(country_name_in(code, "en"), None, "{code}");
        }
    }

    #[test]
    fn sorts_by_the_name_in_the_language() {
        let mut codes: Vec<String> = ["ch", "at", "zz", "de"].map(String::from).into();
        sort_by_name_in(&mut codes, "en");
        assert_eq!(codes, ["at", "de", "ch", "zz"]);
        // German puts Österreich with the O, not after Z.
        let mut codes: Vec<String> = ["ch", "at", "nl", "de"].map(String::from).into();
        sort_by_name_in(&mut codes, "de");
        assert_eq!(codes, ["de", "nl", "at", "ch"]);
    }

    #[test]
    fn the_table_is_sorted_and_matches_the_catalogue_languages() {
        assert!(COUNTRY_NAMES.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(COUNTRY_NAMES
            .iter()
            .all(|(_, names)| names.iter().all(|name| !name.is_empty())));
        assert_eq!(crate::i18n::catalogue_languages(), LANGUAGES);
        for order in COUNTRY_ORDER {
            let mut places = order.to_vec();
            places.sort_unstable();
            assert!(places
                .iter()
                .enumerate()
                .all(|(place, &at)| usize::from(at) == place));
        }
    }
}
