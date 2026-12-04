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
