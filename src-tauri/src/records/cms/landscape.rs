//! Reads the CMS Landscape CSV: one row for each contract, plan, segment and county.
//!
//! Money is written as `"$2,400.00 "`, and "Not Applicable" means the plan has none. The file names
//! counties but has no county codes, so each name is matched to a code, never guessed.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::Read,
};

use super::{
    Id, contract,
    figures::{self, FIGURES, Get, Source, Value},
    text::Decoder,
    three_digits,
};
use crate::records::counties::{self, Place};

pub const YEAR: &str = "Contract Year";
pub const STATE: &str = "State Territory Abbreviation";
pub const COUNTY: &str = "County Name";
pub const CONTRACT: &str = "Contract ID";
pub const PLAN: &str = "Plan ID";
pub const SEGMENT: &str = "Segment ID";
pub const NAME: &str = "Plan Name";
pub const CARRIER: &str = "Organization Marketing Name";
pub const PARENT: &str = "Parent Organization Name";
pub const TYPE: &str = "Plan Type";
pub const SNP: &str = "SNP Type";
pub const CATEGORY: &str = "Contract Category Type";

/// Without these the file is not a Landscape file.
pub const REQUIRED: &[&str] = &[YEAR, STATE, COUNTY, CONTRACT, PLAN, SEGMENT, NAME, CARRIER, TYPE];
const DETAIL: &[&str] = &[PARENT, SNP, CATEGORY];

/// Money such as `"$2,400.00 "` in cents. "Not Applicable" is none, which is not the same as unknown.
pub fn money(text: &str) -> Value {
    let text = text.trim();
    if text.is_empty() {
        Value::unknown("empty")
    } else if text.eq_ignore_ascii_case("Not Applicable") {
        Value::none()
    } else {
        match super::dollars(text) {
            Some(Some(cents)) => Value::amount(cents),
            _ => Value::unknown("unreadable"),
        }
    }
}

/// A star rating such as `4.5`, in tenths of a star.
pub fn stars(text: &str) -> Value {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    if lower == "not applicable" {
        return Value::none();
    }
    if lower.contains("too new") {
        return Value::unknown("too_new");
    }
    if lower.contains("not enough data") {
        return Value::unknown("not_enough_data");
    }
    match super::dollars(text) {
        Some(Some(hundredths)) if hundredths <= 500 && hundredths % 10 == 0 => Value::stars(hundredths / 10),
        _ if text.is_empty() => Value::unknown("empty"),
        _ => Value::unknown("unreadable"),
    }
}

pub fn yes_no(text: &str) -> Value {
    match text.trim().to_ascii_lowercase().as_str() {
        "yes" => Value::yes(),
        "no" => Value::no(),
        "" => Value::unknown("empty"),
        _ => Value::unknown("unreadable"),
    }
}

/// The consolidated premium, or the only part a plan has when CMS leaves the total out.
pub fn total_premium(g: Get) -> Value {
    let total = money(g("Monthly Consolidated Premium (Part C + D)"));
    if total.kind == figures::Kind::Amount {
        return total;
    }
    let part_c = money(g("Part C Premium"));
    if g(figures::DRUGS).eq_ignore_ascii_case("No") && part_c.kind == figures::Kind::Amount {
        return part_c;
    }
    // Only a drug plan has no Part C premium. A cost plan can say "Not Applicable" too, and its
    // medical premium isn't given.
    if part_c.kind == figures::Kind::None && g(CATEGORY).eq_ignore_ascii_case("PDP") {
        return money(g("Part D Total Premium")).not_applicable();
    }
    Value::unknown("not_given")
}

/// The in-network maximum out-of-pocket. "Not Applicable" for a drug plan means it has none, and for
/// a medical plan that it has no limit.
pub fn moop(g: Get) -> Value {
    let value = money(g("In-Network Maximum Out-of-Pocket (MOOP) Amount"));
    match value.kind {
        figures::Kind::None if g(CATEGORY).eq_ignore_ascii_case("PDP") => value.note("not_applicable"),
        figures::Kind::None => value.note("no_limit"),
        _ => value,
    }
}

/// The contract, plan and segment of a row, padded as stored. A bad part makes the row unusable.
pub fn id(contract_id: &str, plan: &str, segment: &str) -> Option<Id> {
    Some((contract(contract_id)?, three_digits(plan)?, three_digits(segment)?))
}

/// Employer and union plans are not sold to individuals.
pub fn employer(id: &Id) -> bool {
    id.0.starts_with('E') || id.1.parse::<u32>().is_ok_and(|n| n >= 800)
}

/// "CY2027_Landscape_202611.csv" gives 2027 and "202611".
pub fn name_parts(file: &str) -> (Option<i64>, Option<String>) {
    // A download is named like "cy2027-landscape-202611.zip".
    let lower = file.to_ascii_lowercase().replace('-', "_");
    let digits_after = |mark: &str, count: usize| {
        let at = lower.find(mark)? + mark.len();
        let digits: String = lower[at..].chars().take_while(char::is_ascii_digit).collect();
        (digits.len() == count).then_some(digits)
    };
    let year = digits_after("cy", 4).and_then(|y| y.parse().ok());
    (year, digits_after("landscape_", 6))
}

#[derive(Debug, Default)]
pub struct Plan {
    /// Every wanted column the file has, from the plan's first row.
    pub values: HashMap<&'static str, String>,
    /// Columns whose value differs between the plan's rows. Their figures are unknown.
    pub conflicts: BTreeSet<&'static str>,
}

impl Plan {
    pub fn get(&self, column: &str) -> &str {
        self.values.get(column).map_or("", String::as_str)
    }

    pub fn drug_plan(&self) -> bool {
        self.get(CATEGORY).eq_ignore_ascii_case("PDP") || self.get(TYPE).eq_ignore_ascii_case("PDP")
    }
}

#[derive(Debug, Default)]
pub struct Landscape {
    pub plans: BTreeMap<Id, Plan>,
    pub areas: BTreeSet<(Id, String)>,
    /// State and county name, with the rows that named it and whether it is a territory.
    pub unmatched: BTreeMap<(String, String), (u64, bool)>,
    pub left_out: BTreeMap<&'static str, u64>,
    /// Required columns that are absent. The file can't be used.
    pub missing: Vec<&'static str>,
    /// Figure columns that are absent. Their figures are unknown for every plan.
    pub absent: BTreeSet<&'static str>,
    /// The plan year of the first row.
    pub year_found: Option<i64>,
    /// The file stopped being readable partway, so nothing from it is used.
    pub broken: bool,
}

/// Every column the import uses.
fn wanted() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = REQUIRED.iter().chain(DETAIL).copied().collect();
    for figure in FIGURES.iter().filter(|f| f.source == Source::Landscape) {
        for column in figure.columns {
            if !out.contains(column) {
                out.push(column);
            }
        }
    }
    out
}

/// Reads the file row by row. Only plan-level values and matched counties are kept.
pub fn read(input: &mut dyn Read, file: &str, year: i64, decoder: &mut Decoder) -> Landscape {
    let mut out = Landscape::default();
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(input);
    let headers: Vec<String> = match reader.byte_headers() {
        Ok(h) => h
            .iter()
            .map(|b| decoder.text(file, b).trim_start_matches('\u{feff}').to_ascii_lowercase())
            .collect(),
        Err(_) => vec![],
    };
    // A column that is there twice is read from its first place.
    let position = |name: &str| headers.iter().position(|h| *h == name.to_ascii_lowercase());
    out.missing = REQUIRED.iter().filter(|c| position(c).is_none()).copied().collect();
    if !out.missing.is_empty() {
        return out;
    }
    let columns: Vec<(&'static str, usize)> = wanted()
        .into_iter()
        .filter_map(|c| match position(c) {
            Some(at) => Some((c, at)),
            None => {
                out.absent.insert(c);
                None
            }
        })
        .collect();
    let mut record = csv::ByteRecord::new();
    loop {
        match reader.read_byte_record(&mut record) {
            Ok(false) => break,
            Ok(true) => {}
            Err(error) if matches!(error.kind(), csv::ErrorKind::Io(_)) => {
                out.broken = true;
                break;
            }
            Err(_) => {
                *out.left_out.entry("unreadable").or_default() += 1;
                continue;
            }
        }
        if record.len() != headers.len() {
            *out.left_out.entry("column_count").or_default() += 1;
            continue;
        }
        decoder.check(file, record.as_slice());
        let values: HashMap<&'static str, String> =
            columns.iter().map(|(name, at)| (*name, decoder.text(file, &record[*at]))).collect();
        if let Some(reason) = row(&mut out, values, year) {
            *out.left_out.entry(reason).or_default() += 1;
        }
    }
    out
}

/// Adds one row. Returns why it was left out.
fn row(out: &mut Landscape, mut values: HashMap<&'static str, String>, year: i64) -> Option<&'static str> {
    let found = values[YEAR].parse::<i64>().ok();
    out.year_found = out.year_found.or(found);
    if found != Some(year) {
        return Some("other_year");
    }
    let Some(id) = id(&values[CONTRACT], &values[PLAN], &values[SEGMENT]) else { return Some("plan_id") };
    if employer(&id) {
        return Some("employer");
    }
    if values[NAME].is_empty() || values[CARRIER].is_empty() {
        return Some("empty_name");
    }
    if values[NAME].chars().count() > 200 || values[CARRIER].chars().count() > 200 {
        return Some("long_name");
    }
    let state = values.remove(STATE).unwrap_or_default();
    let county = values.remove(COUNTY).unwrap_or_default();
    match counties::place(&state, &county) {
        Place::County(fips) => {
            out.areas.insert((id.clone(), fips.to_owned()));
        }
        Place::State(all) => out.areas.extend(all.into_iter().map(|fips| (id.clone(), fips.to_owned()))),
        Place::Territory => out.unmatched.entry((state, county)).or_insert((0, true)).0 += 1,
        Place::Unknown => out.unmatched.entry((state, county)).or_insert((0, false)).0 += 1,
    }
    let plan = out.plans.entry(id).or_default();
    if plan.values.is_empty() {
        plan.values = values;
    } else {
        for (column, value) in values {
            if plan.values.get(column) != Some(&value) {
                plan.conflicts.insert(column);
            }
        }
    }
    None
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::records::cms::figures::Kind;

    /// The CY2027 Landscape header, in its order.
    pub const HEADER: &str = "\u{feff}Contract Year,Contract Category Type,US Territory,State Territory Abbreviation,State Territory Name,County Name,Contract ID,Plan ID,Segment ID,Contract Plan ID,Contract Plan Segment ID,Sanctioned Plan,Parent Organization Name,Contract Name,Organization Marketing Name,Organization Type,Plan Name,Plan Type,Enrollment Capacity Limit Accepted,Enrollment Capacity Limit Amount,Special Needs Plan (SNP) Indicator,SNP Type,SNP Institutional Type,Dual Eligible SNP (D-SNP) Integration Status,D-SNP Applicable Integrated Plan (AIP) Identifier,Chronic or Disabling Condition SNP (C-SNP) Condition Type,Medicare Zero-Dollar Cost Sharing D-SNP,Part D Coverage Indicator,National PDP,Drug Benefit Category,Drug Benefit Type,Voluntary De Minimis Program Participant,Part D Basic Premium At or Below Regional Benchmark,Low Income Subsidy (LIS) Auto Enrollment,Offers Drug Tier with No Part D Deductible,Annual Part D Deductible Amount,Part D Basic Premium,Part D Supplemental Premium,Part D Total Premium,Low Income Premium Subsidy (LIPS) Amount,Part D LIPS (CMS Pays),Part D Low Income Beneficiary Premium Amount,Part D Out-of-Pocket (OOP) Threshold,Part C Premium,Monthly Consolidated Premium (Part C + D),In-Network Maximum Out-of-Pocket (MOOP) Amount,Part C Summary Star Rating,Part D Summary Star Rating,Overall Star Rating,MA Region Code,MA Region,PDP Region Code,PDP Region\n";

    /// One invented row in the real layout.
    #[allow(clippy::too_many_arguments)]
    pub fn line(
        year: &str,
        category: &str,
        state: &str,
        county: &str,
        id: (&str, &str, &str),
        name: &str,
        plan_type: &str,
        snp: &str,
        drugs: &str,
        money: (&str, &str, &str, &str, &str),
        stars: &str,
    ) -> String {
        let (contract, plan, segment) = id;
        let (deductible, part_d, part_c, total, moop) = money;
        format!(
            "{year},{category},No,{state},Example State,{county},{contract},{plan},{segment},{contract}_{plan},{contract}_{plan}_{segment},No,Example Parent Inc.,EXAMPLE CONTRACT,Example Health Plan,Local Coordinated Care Plan,\"{name}\",{plan_type},No,,No,{snp},Not Applicable,Not Applicable,Not Applicable,Not Applicable,No,{drugs},No,Enhanced,Enhanced Alternative,No,No,No,No,\"{deductible}\",\"$0.00 \",\"$0.00 \",\"{part_d}\",\"$0.00 \",\"$0.00 \",\"$0.00 \",\"$2,100.00 \",\"{part_c}\",\"{total}\",\"{moop}\",{stars},{stars},{stars},,,,\n"
        )
    }

    #[test]
    fn money_not_applicable_stars_and_ids_are_read_exactly() {
        assert_eq!(money("$2,400.00 "), Value::amount(240_000));
        assert_eq!(money("$0.00 "), Value::amount(0));
        assert_eq!(money("Not Applicable"), Value::none());
        assert_eq!(money(""), Value::unknown("empty"));
        assert_eq!(money("$-5.00"), Value::unknown("unreadable"));
        assert_eq!(stars("4.5"), Value::stars(45));
        assert_eq!(stars("5.0"), Value::stars(50));
        assert_eq!(stars("Plan Too New To Be Measured"), Value::unknown("too_new"));
        assert_eq!(stars("Not Enough Data Available"), Value::unknown("not_enough_data"));
        assert_eq!(stars("Not Applicable"), Value::none());
        assert!(stars("6.0").is_unknown() && stars("4.25").is_unknown());
        assert_eq!(id(" h0001 ", "1", "0"), Some(("H0001".into(), "001".into(), "000".into())));
        assert_eq!(id("H0001", "014", " 2 "), Some(("H0001".into(), "014".into(), "002".into())));
        assert_eq!(id("H01", "1", "0"), None);
        assert!(employer(&id("E0001", "001", "0").unwrap()) && employer(&id("H0001", "801", "0").unwrap()));
        assert!(!employer(&id("H0001", "799", "0").unwrap()));
        assert_eq!(name_parts("CY2027_Landscape_202611.csv"), (Some(2027), Some("202611".into())));
        assert_eq!(name_parts("cy2027-landscape-202611.zip"), (Some(2027), Some("202611".into())));
        assert_eq!(name_parts("plans.csv"), (None, None));
        let pairs = [("Part C Premium", "$13.00 ")];
        let g = |c: &str| pairs.iter().find(|p| p.0 == c).map_or("", |p| p.1);
        assert_eq!(total_premium(&g).kind, Kind::Unknown);
    }

    #[test]
    fn rows_become_plans_with_counties_and_left_out_rows_are_counted() {
        let fees = ("$615.00 ", "$12.00 ", "$0.00 ", "$12.00 ", "$5,900.00 ");
        let ma = |state, county, segment| {
            line(
                "2027",
                "MA-PD",
                state,
                county,
                ("H0001", "001", segment),
                "Example Gold (HMO)",
                "HMO",
                "Not Applicable",
                "Yes",
                fees,
                "4.0",
            )
        };
        let mut text = HEADER.to_owned();
        text += &ma("OH", "Warren", "0");
        text += &ma("OH", "Hamilton", "0");
        text += &ma("OH", "Nowhere", "0");
        text += &ma("PR", "San Juan", "0");
        text += &ma("OH", "Warren", "1");
        text += &line(
            "2027",
            "PDP",
            "OH",
            "All Counties",
            ("S0001", "001", "0"),
            "Example Rx",
            "PDP",
            "Not Applicable",
            "Yes",
            ("$615.00 ", "$30.00 ", "Not Applicable", "Not Applicable", "Not Applicable"),
            "3.5",
        );
        text += &line(
            "2027",
            "SNP",
            "OH",
            "Warren",
            ("H0002", "002", "0"),
            "Example Duo",
            "HMO D-SNP",
            "Dual-Eligible",
            "Yes",
            fees,
            "Plan Too New To Be Measured",
        );
        text += &ma("OH", "Warren", "x");
        text += &line(
            "2027",
            "MA",
            "OH",
            "Warren",
            ("E0001", "001", "0"),
            "Employer",
            "PPO",
            "Not Applicable",
            "No",
            fees,
            "4.0",
        );
        text += &line(
            "2026",
            "MA",
            "OH",
            "Warren",
            ("H0003", "001", "0"),
            "Old",
            "PPO",
            "Not Applicable",
            "No",
            fees,
            "4.0",
        );
        text += "2027,short\n";
        let mut decoder = Decoder::default();
        let read = read(&mut text.as_bytes(), "CY2027_Landscape_202611.csv", 2027, &mut decoder);
        assert!(read.missing.is_empty() && read.absent.is_empty());
        assert_eq!(read.year_found, Some(2027));
        assert_eq!(read.plans.len(), 4);
        let key = |c: &str, p: &str, s: &str| (c.to_owned(), p.to_owned(), s.to_owned());
        let gold = &read.plans[&key("H0001", "001", "000")];
        assert_eq!(gold.get(NAME), "Example Gold (HMO)");
        assert!(gold.conflicts.is_empty() && !gold.drug_plan());
        assert!(read.plans[&key("S0001", "001", "000")].drug_plan());
        assert_eq!(read.plans[&key("H0002", "002", "000")].get(SNP), "Dual-Eligible");
        let counties_of = |id: &Id| read.areas.iter().filter(|(i, _)| i == id).count();
        assert_eq!(counties_of(&key("H0001", "001", "000")), 2, "the plan keeps its other counties");
        assert_eq!(counties_of(&key("S0001", "001", "000")), 88);
        assert_eq!(read.unmatched[&("OH".into(), "Nowhere".into())], (1, false));
        assert_eq!(read.unmatched[&("PR".into(), "San Juan".into())], (1, true));
        let left: Vec<_> = read.left_out.iter().map(|(r, n)| (*r, *n)).collect();
        assert_eq!(left, [("column_count", 1), ("employer", 1), ("other_year", 1), ("plan_id", 1)]);
    }

    #[test]
    fn a_file_without_the_landscape_columns_names_them() {
        let mut decoder = Decoder::default();
        let read = read(&mut "Contract ID,Plan Name\nH0001,A\n".as_bytes(), "x.csv", 2027, &mut decoder);
        assert!(read.missing.contains(&YEAR) && read.missing.contains(&COUNTY));
        assert!(!read.missing.contains(&CONTRACT));
        let without_stars = HEADER.replace(",Overall Star Rating", ",Other");
        let read = read_text(&without_stars);
        assert!(read.missing.is_empty());
        assert_eq!(read.absent.iter().copied().collect::<Vec<_>>(), ["Overall Star Rating"]);
    }

    fn read_text(text: &str) -> Landscape {
        read(&mut text.as_bytes(), "x.csv", 2027, &mut Decoder::default())
    }

    #[test]
    fn a_value_that_differs_between_counties_is_marked() {
        let fees = |moop| ("$0.00 ", "$0.00 ", "$0.00 ", "$0.00 ", moop);
        let row = |county, moop| {
            line(
                "2027",
                "MA",
                "OH",
                county,
                ("H0001", "001", "0"),
                "A",
                "HMO",
                "Not Applicable",
                "No",
                fees(moop),
                "4.0",
            )
        };
        let text = format!("{HEADER}{}{}", row("Warren", "$5,900.00 "), row("Hamilton", "$6,900.00 "));
        let read = read_text(&text);
        let plan = read.plans.values().next().unwrap();
        assert_eq!(
            plan.conflicts.iter().copied().collect::<Vec<_>>(),
            ["In-Network Maximum Out-of-Pocket (MOOP) Amount"]
        );
    }
}
