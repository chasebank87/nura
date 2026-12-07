//! Local tags for a news item (spec §8.2): the states, counties, carriers and contract ids its title and
//! summary name. It matches public names only, on the device, and reads nothing from the book.

use crate::records::{counties, market::Tags};

/// Carriers by the names news uses for them, each with the name Nura tags. Government and carrier sources
/// only (D5), so this is the major MA carriers of `web_research`'s list.
const CARRIERS: &[(&str, &str)] = &[
    ("UnitedHealthcare", "UnitedHealthcare"),
    ("UnitedHealth Group", "UnitedHealthcare"),
    ("Humana", "Humana"),
    ("Aetna", "Aetna"),
    ("CVS Health", "Aetna"),
    ("Elevance Health", "Elevance Health"),
    ("Anthem", "Elevance Health"),
    ("Centene", "Centene"),
    ("Wellcare", "Centene"),
    ("Molina", "Molina Healthcare"),
    ("Devoted Health", "Devoted Health"),
    ("Alignment Health", "Alignment Health"),
    ("SCAN Health Plan", "SCAN Health Plan"),
    ("Health Care Service Corporation", "HCSC"),
    ("HCSC", "HCSC"),
    ("Cigna", "Cigna"),
    ("Kaiser Permanente", "Kaiser Permanente"),
    ("Blue Cross", "Blue Cross Blue Shield"),
    ("Blue Shield", "Blue Cross Blue Shield"),
];

/// The carrier names tags use, each once, in the list's order. The news quarantine picks from these.
pub fn carrier_names() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    for (_, name) in CARRIERS {
        if !out.contains(name) {
            out.push(name);
        }
    }
    out
}

/// Whether `text[at..at + len]` stands alone as a word or phrase.
fn alone(text: &str, at: usize, len: usize) -> bool {
    let word = |c: char| c.is_alphanumeric();
    !text[..at].ends_with(word) && !text[at + len..].starts_with(word)
}

/// The places where `name` stands alone in `text`.
fn found(text: &str, name: &str) -> Vec<usize> {
    text.match_indices(name).filter(|(at, _)| alone(text, *at, name.len())).map(|(at, _)| at).collect()
}

fn add(list: &mut Vec<String>, value: &str) {
    if !list.iter().any(|v| v == value) {
        list.push(value.to_owned());
    }
}

/// The tags of a title and summary.
pub fn tag(title: &str, summary: &str) -> Tags {
    let mut text = format!("{title}\n{summary}");
    let mut tags = Tags::default();
    // Longer state names first, so "West Virginia" is one state and its "Virginia" isn't another.
    let mut states: Vec<(&str, &str)> = counties::states().map(|(_, abbr, name)| (abbr, name)).collect();
    states.sort_by_key(|(_, name)| std::cmp::Reverse(name.len()));
    for (abbr, name) in states {
        let at = found(&text, name);
        if at.is_empty() {
            continue;
        }
        add(&mut tags.states, abbr);
        // Blank the name out so a shorter one inside it doesn't match again.
        for start in at {
            text.replace_range(start..start + name.len(), &" ".repeat(name.len()));
        }
    }
    let original = format!("{title}\n{summary}");
    // A county counts only in a state the item names, so "Warren County" alone tags nothing. A name that
    // several of those states have counts where the text says which, as in "Warren County, Ohio".
    let mut matches: Vec<(&str, &str, &str)> = vec![];
    for state in &tags.states {
        let state_name = counties::states().find(|(_, abbr, _)| abbr == state).map_or("", |(_, _, n)| n);
        for (fips, name) in counties::of_state(state).unwrap_or_default() {
            if !found(&original, name).is_empty() {
                matches.push((fips.as_str(), name.as_str(), state_name));
            }
        }
    }
    for (fips, name, state_name) in &matches {
        let shared = matches.iter().filter(|(_, other, _)| other == name).count() > 1;
        if !shared || original.contains(&format!("{name}, {state_name}")) {
            add(&mut tags.counties, fips);
        }
    }
    let lower = original.to_lowercase();
    for (said, carrier) in CARRIERS {
        if !found(&lower, &said.to_lowercase()).is_empty() {
            add(&mut tags.carriers, carrier);
        }
    }
    for word in original.split(|c: char| !c.is_ascii_alphanumeric()) {
        if let Some(contract) = crate::ai::wire::Contract::parse(word) {
            add(&mut tags.contracts, &contract.to_string());
        }
    }
    tags.states.sort();
    tags.counties.sort();
    tags.carriers.sort();
    tags.contracts.sort();
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_counties_carriers_and_contracts_are_tagged() {
        let tags = tag(
            "Humana leaves Warren County, Ohio",
            "Plans under contract H1234 end in West Virginia. Blue Cross stays.",
        );
        assert_eq!(tags.states, ["OH", "WV"]);
        assert_eq!(tags.counties, ["39165"]);
        assert_eq!(tags.carriers, ["Blue Cross Blue Shield", "Humana"]);
        assert_eq!(tags.contracts, ["H1234"]);
    }

    #[test]
    fn a_county_needs_its_state_and_a_word_needs_to_stand_alone() {
        let tags = tag("Warren County news", "Humanadata and H12345 and Ohioan voters");
        assert_eq!(tags, Tags::default());
    }
}
