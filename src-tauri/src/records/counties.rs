//! County names with their state, and the counties a ZIP can be in. The user always has the last word.

use std::{collections::HashMap, sync::LazyLock};

use serde::{Deserialize, Serialize};

use crate::error::Result;

#[derive(Deserialize)]
struct Raw(String, String, String, Vec<(String, String)>);

#[derive(Serialize)]
pub struct State {
    fips: &'static str,
    abbr: &'static str,
    name: &'static str,
    counties: &'static [(String, String)],
}

static DATA: LazyLock<Vec<Raw>> =
    LazyLock::new(|| serde_json::from_str(include_str!("counties.json")).expect("bundled counties"));

static NAMES: LazyLock<HashMap<&'static str, (&'static str, &'static str)>> = LazyLock::new(|| {
    DATA.iter()
        .flat_map(|s| s.3.iter().map(|(fips, name)| (fips.as_str(), (name.as_str(), s.1.as_str()))))
        .collect()
});

/// The county and its state's two letters, such as ("Warren County", "OH").
pub fn find(fips: &str) -> Option<(&'static str, &'static str)> {
    NAMES.get(fips).copied()
}

pub fn known(fips: &str) -> bool {
    NAMES.contains_key(fips)
}

/// True for a two-digit state code in this list.
pub fn state_known(fips: &str) -> bool {
    DATA.iter().any(|s| s.0 == fips)
}

/// True for a state's two letters in this list, such as "OH".
pub fn state_abbr_known(abbr: &str) -> bool {
    DATA.iter().any(|s| s.1 == abbr)
}

/// Every state as (two-digit FIPS, two letters, name), such as ("39", "OH", "Ohio").
pub fn states() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    DATA.iter().map(|s| (s.0.as_str(), s.1.as_str(), s.2.as_str()))
}

/// A state's counties, by its two letters, as (FIPS, name) pairs.
pub fn of_state(abbr: &str) -> Option<&'static [(String, String)]> {
    DATA.iter().find(|s| s.1 == abbr).map(|s| s.3.as_slice())
}

/// Every state and county name, such as "Ohio" and "Hamilton County". The assistant's redactor doesn't ask
/// about a word that is part of a place's name.
pub fn place_names() -> impl Iterator<Item = &'static str> {
    DATA.iter().flat_map(|s| std::iter::once(s.2.as_str()).chain(s.3.iter().map(|(_, name)| name.as_str())))
}

/// The counties with this name, in one state or in all of them. The name is matched as `normalize` writes
/// it, so "St. Clair" finds "Saint Clair County".
pub fn named(county: &str, state: Option<&str>) -> Vec<&'static str> {
    let key = normalize(county);
    let mut out: Vec<&'static str> = DATA
        .iter()
        .filter(|s| state.is_none_or(|abbr| s.1 == abbr))
        .flat_map(|s| s.3.iter())
        .filter(|(_, name)| normalize(name) == key)
        .map(|(fips, _)| fips.as_str())
        .collect();
    out.sort_unstable();
    out
}

/// Where a state and county name from a CMS file points.
#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    County(&'static str),
    /// "All Counties": every county in the state.
    State(Vec<&'static str>),
    /// Puerto Rico and the other territories, which this list does not have.
    Territory,
    Unknown,
}

/// Names that still differ after normalizing, mostly counties renamed after this list was made.
/// Each maps a state and a CMS spelling to the code this list uses.
const SPELLINGS: &[(&str, &str, &str)] = &[
    ("SD", "Oglala Lakota", "46113"),
    ("AK", "Kusilvak", "02270"),
    ("AK", "Chugach", "02261"),
    ("AK", "Copper River", "02261"),
    ("AK", "Petersburg", "02280"),
    ("AK", "Wrangell", "02280"),
    ("AK", "Prince of Wales-Hyder", "02201"),
    ("AK", "Hoonah-Angoon", "02232"),
];

/// Lower case, without the county word, with "St." as "saint", and without spaces, periods, apostrophes,
/// hyphens and accents. "De Kalb", "DeKalb County" and "Dekalb" are the same.
pub fn normalize(name: &str) -> String {
    let mut text = name.trim().to_lowercase();
    for word in [" city and borough", " census area", " municipality", " borough", " parish", " county"] {
        if let Some(cut) = text.strip_suffix(word) {
            text = cut.to_owned();
            break;
        }
    }
    let words: Vec<&str> = text
        .split(' ')
        .map(|w| match w {
            "st." | "st" => "saint",
            "ste." | "ste" => "sainte",
            other => other,
        })
        .collect();
    words
        .concat()
        .chars()
        .filter(|c| !matches!(c, '.' | '\'' | '\u{2019}' | '-'))
        .map(|c| match c {
            'ñ' => 'n',
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            other => other,
        })
        .collect()
}

static BY_NAME: LazyLock<HashMap<(&'static str, String), &'static str>> = LazyLock::new(|| {
    DATA.iter()
        .flat_map(|s| s.3.iter().map(move |(fips, name)| ((s.1.as_str(), normalize(name)), fips.as_str())))
        .collect()
});

/// Matches a state's two letters and a county name as CMS writes them. Nothing is guessed.
pub fn place(state: &str, county: &str) -> Place {
    let state = state.trim().to_ascii_uppercase();
    let Some(found) = DATA.iter().find(|s| s.1 == state) else { return Place::Territory };
    if county.trim().eq_ignore_ascii_case("All Counties") {
        return Place::State(found.3.iter().map(|(fips, _)| fips.as_str()).collect());
    }
    let key = normalize(county);
    if let Some((_, _, fips)) = SPELLINGS.iter().find(|(s, name, _)| *s == state && normalize(name) == key) {
        return Place::County(fips);
    }
    BY_NAME.get(&(found.1.as_str(), key)).map_or(Place::Unknown, |fips| Place::County(fips))
}

/// ZIP code tabulation areas from the 2010 census. `zips.txt` names its source.
static ZIPS: LazyLock<HashMap<&'static str, Vec<&'static str>>> = LazyLock::new(|| {
    let mut out: HashMap<_, Vec<_>> = HashMap::new();
    for line in include_str!("zips.txt").lines().filter(|l| !l.starts_with('#')) {
        let mut parts = line.split(' ');
        let fips = parts.next().unwrap_or_default();
        for zip in parts {
            out.entry(zip).or_default().push(fips);
        }
    }
    out
});

/// The counties that a ZIP, with or without its last four digits, can be in. Empty when unknown.
pub fn candidates(zip: &str) -> &'static [&'static str] {
    let zip = zip.trim();
    let five = match zip.split_once('-') {
        Some((five, four)) if four.len() == 4 && four.bytes().all(|b| b.is_ascii_digit()) => five,
        Some(_) => return &[],
        None => zip,
    };
    ZIPS.get(five).map_or(&[], Vec::as_slice)
}

#[tauri::command]
pub async fn zip_counties(shared: crate::app::App<'_>, zip: String) -> Result<Vec<&'static str>> {
    crate::app::read(&shared, move |_| Ok(candidates(&zip).to_vec())).await
}

#[tauri::command]
pub async fn county_list(shared: crate::app::App<'_>) -> Result<Vec<State>> {
    crate::app::read(&shared, |_| {
        Ok(DATA.iter().map(|s| State { fips: &s.0, abbr: &s.1, name: &s.2, counties: &s.3 }).collect())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zip_suggests_only_the_counties_it_touches() {
        assert_eq!(candidates("45040"), ["39165"]);
        assert_eq!(candidates(" 45040-1234 "), ["39165"]);
        let several = [
            ("45066", &["39113", "39165"][..]),
            ("45014", &["39017"]),
            ("45140", &["39025", "39061", "39165"]),
            ("33101", &["12086"]),
        ];
        for (zip, counties) in several {
            assert_eq!(candidates(zip), counties, "{zip}");
        }
        for none in ["00000", "", "4504", "45040-12", "45040-abcd", "abcde"] {
            assert!(candidates(none).is_empty(), "{none}");
        }
        assert!(ZIPS.len() > 32_000);
        assert!(ZIPS.values().flatten().all(|fips| known(fips)), "every candidate has a name");
        assert!(ZIPS.keys().all(|z| z.len() == 5 && z.bytes().all(|b| b.is_ascii_digit())));
        assert!(ZIPS.values().all(|c| c.is_sorted()));
        assert!(include_str!("zips.txt").starts_with("# ZIP code tabulation areas"));
    }

    #[test]
    fn cms_county_names_match_known_codes_and_nothing_is_guessed() {
        for (state, name, fips) in [
            ("IN", "De Kalb", "18033"),
            ("IN", "DeKalb", "18033"),
            ("GA", "DeKalb", "13089"),
            ("IL", "LaSalle", "17099"),
            ("LA", "LaSalle", "22059"),
            ("MO", "St. Louis City", "29510"),
            ("MO", "St. Louis", "29189"),
            ("MO", "Ste. Genevieve", "29186"),
            ("MD", "Baltimore City", "24510"),
            ("PA", "McKean", "42083"),
            ("VA", "James City", "51095"),
            ("MD", "Prince George's", "24033"),
            ("NM", "Doña Ana", "35013"),
            ("SD", "Oglala Lakota", "46113"),
            ("AK", "Kusilvak", "02270"),
            ("NV", "Carson City", "32510"),
            ("FL", "Miami-Dade", "12086"),
        ] {
            assert_eq!(place(state, name), Place::County(fips), "{state} {name}");
        }
        assert_eq!(place("PR", "San Juan"), Place::Territory);
        assert_eq!(place("GU", "All Counties"), Place::Territory);
        assert_eq!(place("OH", "Example"), Place::Unknown);
        assert_eq!(place("KY", "Hamilton"), Place::Unknown, "a name from another state is not used");
        assert_eq!(BY_NAME.len(), NAMES.len(), "no two counties of a state normalize alike");
        let Place::State(all) = place("oh", "All Counties") else { panic!("whole state") };
        assert_eq!(all.len(), 88);
        assert!(all.contains(&"39165"));
        for (state, name, fips) in SPELLINGS {
            assert_eq!(find(fips).map(|f| f.1), Some(*state), "{name}");
        }
    }

    #[test]
    fn same_named_counties_differ_by_state_and_state_rows_are_gone() {
        assert_eq!(find("39165"), Some(("Warren County", "OH")));
        assert_eq!(find("21227"), Some(("Warren County", "KY")));
        assert_eq!(find("24033"), Some(("Prince George's County", "MD")));
        assert_eq!(find("12086"), Some(("Miami-Dade County", "FL")));
        assert_eq!(find("19141"), Some(("O'Brien County", "IA")));
        assert!(!known("39000") && !known("99999") && !known(""));
        assert_eq!(DATA.len(), 51);
        assert!(NAMES.keys().all(|k| !k.ends_with("000")));
    }
}
