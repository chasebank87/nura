//! The CMS market files (spec §8.1): where their pages link them, how their zips open, and how each file's
//! CSV reads. Every parser finds its header row by name, so a column CMS adds or moves doesn't break it, and
//! keeps CMS's blank counts blank.

use std::io::{Cursor, Read};

use super::fetch::{Checked, HUB, Host};
use crate::records::{
    cms::download::links,
    counties,
    market::{Crosswalk, Enrollment, Measure, Penetration},
};

// ---- Links ----

/// The first `20YY-MM` in a name, such as `2026-11`.
pub fn month_in(name: &str) -> Option<String> {
    let b = name.as_bytes();
    (0..b.len().saturating_sub(6)).find_map(|i| {
        let w = &b[i..i + 7];
        let ok = w[0] == b'2'
            && w[1] == b'0'
            && w[2..4].iter().all(u8::is_ascii_digit)
            && (w[4] == b'-' || w[4] == b'_')
            && w[5..7].iter().all(u8::is_ascii_digit)
            && (b"01"[..] <= w[5..7] && w[5..7] <= b"12"[..])
            && !b.get(i + 7).is_some_and(u8::is_ascii_digit);
        ok.then(|| format!("{}-{}", &name[i..i + 4], &name[i + 5..i + 7]))
    })
}

/// The first year from 2000 to 2099 in a name, standing alone.
pub fn year_in(name: &str) -> Option<i64> {
    let b = name.as_bytes();
    (0..b.len().saturating_sub(3)).find_map(|i| {
        let w = &b[i..i + 4];
        let alone = (i == 0 || !b[i - 1].is_ascii_digit()) && !b.get(i + 4).is_some_and(u8::is_ascii_digit);
        let ok = alone && w[0] == b'2' && w[1] == b'0' && w.iter().all(u8::is_ascii_digit);
        ok.then(|| name[i..i + 4].parse().ok()).flatten()
    })
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or_default().to_ascii_lowercase()
}

/// Every allowed CMS address a page links to.
fn checked_links(html: &str) -> Vec<Checked> {
    links(html).iter().filter_map(|p| Checked::new(Host::CmsGov, p)).collect()
}

/// The zips a page links whose file name passes `test`, shortest name first, so a plain file wins over
/// an `-alt-` one.
pub fn zips(html: &str, test: impl Fn(&str) -> bool) -> Vec<Checked> {
    let mut found: Vec<Checked> =
        checked_links(html).into_iter().filter(|c| c.is_file() && test(&file_name(c.path()))).collect();
    found.sort_by_key(|c| (c.path().len(), c.path().to_owned()));
    found.dedup();
    found
}

/// Release pages under the hub that a page links, each with what it is about.
pub fn pages(html: &str, test: impl Fn(&str) -> bool) -> Vec<Checked> {
    let mut found: Vec<Checked> = checked_links(html)
        .into_iter()
        .filter(|c| !c.is_file() && c.path().starts_with(HUB) && test(&file_name(c.path())))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The newest month that a list of addresses names, with the address.
pub fn newest_month(found: Vec<Checked>) -> Option<(String, Checked)> {
    found
        .into_iter()
        .filter_map(|c| month_in(&file_name(c.path())).map(|m| (m, c)))
        .max_by(|a, b| a.0.cmp(&b.0))
}

/// The newest year that a list of addresses names, with the address.
pub fn newest_year(found: Vec<Checked>) -> Option<(i64, Checked)> {
    found.into_iter().filter_map(|c| year_in(&file_name(c.path())).map(|y| (y, c))).max_by_key(|a| a.0)
}

// ---- Zips ----

/// Most files a market zip may hold, and the most its CSVs may unzip to, all together.
const ENTRIES: usize = 200;
const UNZIPPED: u64 = 400 * 1024 * 1024;

/// Each CSV in a zip whose name passes `test`, as text. `None` when it isn't a zip that opens, or its CSVs
/// unzip to more than 400 MB together.
pub fn csvs(zip: &[u8], test: impl Fn(&str) -> bool) -> Option<Vec<(String, String)>> {
    csvs_within(zip, test, UNZIPPED)
}

/// `csvs` with the cap on what the CSVs unzip to. A file is never cut short: one that would pass the cap
/// refuses the whole zip, whatever size its header claims.
fn csvs_within(zip: &[u8], test: impl Fn(&str) -> bool, limit: u64) -> Option<Vec<(String, String)>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip)).ok()?;
    if archive.len() > ENTRIES {
        return None;
    }
    let mut left = limit;
    let mut out = vec![];
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).ok()?;
        let name = entry.name().ok()?.to_string();
        let lower = name.to_ascii_lowercase();
        if !entry.is_file() || !lower.ends_with(".csv") || !test(&lower) {
            continue;
        }
        if entry.size() > left {
            return None;
        }
        let mut bytes = vec![];
        (&mut entry).take(left + 1).read_to_end(&mut bytes).ok()?;
        left = left.checked_sub(bytes.len() as u64)?;
        // CMS saves some files in Windows-1252. The few characters outside ASCII are names, which read
        // well enough either way.
        let text =
            String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|b| *b as char).collect());
        out.push((name, text.trim_start_matches('\u{feff}').to_owned()));
    }
    Some(out)
}

// ---- CSV ----

fn rows(text: &str) -> Vec<Vec<String>> {
    let mut reader = csv::ReaderBuilder::new().has_headers(false).flexible(true).from_reader(text.as_bytes());
    reader.records().filter_map(|r| r.ok()).map(|r| r.iter().map(|c| c.trim().to_owned()).collect()).collect()
}

fn squash(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase()
}

/// The table under the first row that names every one of `needed`, as a column finder and the rows.
struct Table {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Table {
    fn find(text: &str, needed: &[&str]) -> Option<Self> {
        let mut all = rows(text);
        let at = all.iter().position(|row| {
            let names: Vec<String> = row.iter().map(|c| squash(c)).collect();
            needed.iter().all(|n| names.contains(&squash(n)))
        })?;
        let header = all[at].iter().map(|c| squash(c)).collect();
        let rows = all.split_off(at + 1);
        Some(Table { header, rows })
    }

    fn column(&self, names: &[&str]) -> Option<usize> {
        names.iter().find_map(|n| self.header.iter().position(|h| *h == squash(n)))
    }
}

fn cell(row: &[String], at: Option<usize>) -> &str {
    at.and_then(|i| row.get(i)).map_or("", String::as_str)
}

/// A count as CMS writes it. A blank, `*` or any other mark of a small group stays `None`.
fn count(text: &str) -> Option<i64> {
    let digits: String = text.chars().filter(|c| *c != ',').collect();
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok()).flatten()
}

/// A county code from the bundled list, with a dropped leading zero put back.
fn fips(text: &str) -> Option<String> {
    let digits = text.trim();
    if digits.is_empty() || digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let code = format!("{digits:0>5}");
    counties::known(&code).then_some(code)
}

fn contract(text: &str) -> Option<String> {
    crate::ai::wire::Contract::parse(text.trim()).map(|c| c.to_string())
}

/// Monthly MA Enrollment by State/County/Contract. Rows without a known county or a contract id, such as
/// CMS's "Pending State/County" lines, are left out. A blank count stays blank.
pub fn enrollment(text: &str) -> Option<Vec<Enrollment>> {
    let table = Table::find(text, &["Contract Number", "FIPS Code", "Enrolled"])?;
    let at = |names: &[&str]| table.column(names);
    let (c, f, e) =
        (at(&["Contract Number"]), at(&["FIPS Code", "FIPS State County Code"]), at(&["Enrolled"]));
    let (org, parent, kind) = (
        at(&["Organization Marketing Name", "Organization Name"]),
        at(&["Parent Organization"]),
        at(&["Plan Type", "Organization Type"]),
    );
    let mut out = vec![];
    for row in &table.rows {
        let (Some(county), Some(contract)) = (fips(cell(row, f)), contract(cell(row, c))) else { continue };
        let state = counties::find(&county).map(|(_, s)| s.to_owned()).unwrap_or_default();
        out.push(Enrollment {
            state,
            county_fips: county,
            contract,
            organization: cell(row, org).to_owned(),
            parent: cell(row, parent).to_owned(),
            plan_type: cell(row, kind).to_owned(),
            enrolled: count(cell(row, e)),
        });
    }
    Some(out)
}

/// MA State/County Penetration. A blank count or percent stays blank.
pub fn penetration(text: &str) -> Option<Vec<Penetration>> {
    let table = Table::find(text, &["Eligibles", "Enrolled", "Penetration"])?;
    let at = |names: &[&str]| table.column(names);
    let (whole, st, co) = (at(&["FIPSCD", "FIPS"]), at(&["FIPS State Code"]), at(&["FIPS County Code"]));
    let (name, el, en, pe) =
        (at(&["County Name"]), at(&["Eligibles"]), at(&["Enrolled"]), at(&["Penetration"]));
    let mut out = vec![];
    for row in &table.rows {
        let code = match (whole, st, co) {
            (Some(_), _, _) => cell(row, whole).to_owned(),
            (None, Some(_), Some(_)) => format!("{:0>2}{:0>3}", cell(row, st), cell(row, co)),
            _ => continue,
        };
        let Some(county) = fips(&code) else { continue };
        let state = counties::find(&county).map(|(_, s)| s.to_owned()).unwrap_or_default();
        let percent = cell(row, pe).trim_end_matches('%').trim();
        out.push(Penetration {
            state,
            county_name: cell(row, name).to_owned(),
            county_fips: county,
            eligibles: count(cell(row, el)),
            enrolled: count(cell(row, en)),
            penetration: percent.parse::<f64>().ok().filter(|p| p.is_finite() && (0.0..=100.0).contains(p)),
        });
    }
    Some(out)
}

/// What a crosswalk status means for a plan of the year before.
fn status(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("new plan") || lower.contains("initial contract") {
        None
    } else if lower.contains("terminat") || lower.contains("non-renew") || lower.contains("nonrenew") {
        Some("terminated")
    } else if lower.contains("consolidated") {
        Some("consolidated")
    } else if lower.contains("sar") || lower.contains("sae") || lower.contains("service area") {
        Some("service_area_change")
    } else if lower.contains("renewal") {
        Some("renewal")
    } else {
        Some("other")
    }
}

/// The three digits of a plan or segment id, with dropped zeros put back.
fn three(text: &str) -> Option<String> {
    let t = text.trim();
    let t = if t.is_empty() { "0" } else { t };
    (t.len() <= 3 && t.bytes().all(|b| b.is_ascii_digit())).then(|| format!("{t:0>3}"))
}

/// The plan crosswalk. New plans have no plan the year before and are left out.
pub fn crosswalk(text: &str) -> Option<Vec<Crosswalk>> {
    let table = Table::find(text, &["Previous Contract ID", "Previous Plan ID", "Status"])?;
    let at = |names: &[&str]| table.column(names);
    let (pc, pp, ps) =
        (at(&["Previous Contract ID"]), at(&["Previous Plan ID"]), at(&["Previous Segment ID"]));
    let (cc, cp, cs) = (at(&["Current Contract ID"]), at(&["Current Plan ID"]), at(&["Current Segment ID"]));
    let st = at(&["Status"]);
    let mut out = vec![];
    for row in &table.rows {
        let Some(status) = status(cell(row, st)) else { continue };
        let (Some(c), Some(p), Some(s)) =
            (contract(cell(row, pc)), three(cell(row, pp)), three(cell(row, ps)))
        else {
            continue;
        };
        let current = match (contract(cell(row, cc)), three(cell(row, cp)), three(cell(row, cs))) {
            (Some(c), Some(p), Some(s)) if status != "terminated" => Some([c, p, s]),
            _ => None,
        };
        out.push(Crosswalk { previous: [c, p, s], current, status: status.to_owned() });
    }
    Some(out)
}

/// A measure column's id and name, from a header such as `C01: Breast Cancer Screening`.
fn measure_header(text: &str) -> Option<(String, String)> {
    let (id, name) = text.split_once(':')?;
    let id = id.trim();
    let b = id.as_bytes();
    let ok = b.len() == 3 && matches!(b[0], b'C' | b'D') && b[1..].iter().all(u8::is_ascii_digit);
    ok.then(|| (id.to_owned(), name.trim().to_owned()))
}

/// What a measure cell says: whole stars, or why there are none. A blank cell says nothing.
fn stars(text: &str) -> Option<(Option<i64>, Option<&'static str>)> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(n) = t.parse::<i64>() {
        return (1..=5).contains(&n).then_some((Some(n), None));
    }
    let lower = t.to_ascii_lowercase();
    Some(if lower.contains("too new") {
        (None, Some("too_new"))
    } else if lower.contains("not enough data") {
        (None, Some("not_enough_data"))
    } else {
        (None, Some("not_rated"))
    })
}

/// The measure-level stars table. The header row is the one that starts with the contract column; the
/// rows above it are CMS's titles.
pub fn measures(text: &str) -> Option<Vec<Measure>> {
    let all = rows(text);
    let at = all.iter().position(|row| {
        row.first().is_some_and(|c| ["contractid", "contractnumber"].contains(&squash(c).as_str()))
    })?;
    let header: Vec<Option<(String, String)>> = all[at].iter().map(|c| measure_header(c)).collect();
    let mut out = vec![];
    for row in &all[at + 1..] {
        let Some(contract) = row.first().and_then(|c| contract(c)) else { continue };
        for (i, found) in header.iter().enumerate() {
            let (Some((id, name)), Some((stars, note))) = (found, row.get(i).and_then(|c| stars(c))) else {
                continue;
            };
            out.push(Measure {
                contract: contract.clone(),
                measure: id.clone(),
                name: name.clone(),
                stars,
                note: note.map(str::to_owned),
            });
        }
    }
    Some(out)
}

/// The contracts on CMS's low-performing list: every contract id in the first column under the header.
pub fn low_performing(text: &str) -> Option<Vec<String>> {
    let all = rows(text);
    let at = all.iter().position(|row| row.first().is_some_and(|c| squash(c).starts_with("contract")))?;
    let mut out: Vec<String> =
        all[at + 1..].iter().filter_map(|row| row.first().and_then(|c| contract(c))).collect();
    out.sort();
    out.dedup();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_and_years_come_from_file_names() {
        assert_eq!(month_in("scc-enrollment-ma-2026-11-zip.zip").as_deref(), Some("2026-11"));
        assert_eq!(month_in("ma-state-county-penetration-2026-13"), None);
        assert_eq!(month_in("penetration_2026_09.zip").as_deref(), Some("2026-09"));
        assert_eq!(year_in("2027-star-ratings-data-tables-oct-8-2026.zip"), Some(2027));
        assert_eq!(year_in("plancrosswalk20271.zip"), None);
        assert_eq!(year_in("plan-crosswalk-2027.zip"), Some(2027));
    }

    #[test]
    fn a_zip_whose_csvs_unzip_past_the_cap_is_refused_not_cut_short() {
        let zip =
            crate::ai::news::tests::zip(&[("a.csv", "12345"), ("b.csv", "67890"), ("c.txt", "xxxxxxxx")]);
        let found = csvs_within(&zip, |_| true, 10).unwrap();
        assert_eq!(found.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["a.csv", "b.csv"]);
        assert_eq!(csvs_within(&zip, |_| true, 9), None, "the second file passes the cap together");
        assert_eq!(csvs_within(&zip, |_| true, 4), None, "the first file alone passes it");
        assert_eq!(csvs_within(&zip, |n| n == "a.csv", 5).unwrap().len(), 1, "a file left out costs nothing");
    }

    #[test]
    fn counts_keep_blanks_blank() {
        assert_eq!(count("1,234"), Some(1234));
        assert_eq!(count(""), None);
        assert_eq!(count("*"), None);
        assert_eq!(count("<11"), None);
        assert_eq!(fips("1001").as_deref(), Some("01001"));
        assert_eq!(fips("99999"), None);
    }
}
