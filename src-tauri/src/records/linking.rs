//! Links policies that have no catalog plan, such as those a printout added with a short product name, to
//! a plan in bulk. Policies that print the same product in the same county are offered together, with the
//! plans sold there that fit best. Medicare Advantage plans are rarely sold across counties.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Batch, Receipt, Row, cms, counties, customers, live, matching, plans, policies, rows, today};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
};

/// Why a linked plan can't be confirmed for the customer's county. A plan is still linked, as the paper said.
pub const REASON: &str = "Linked to a plan from the policy's product";
/// Suggestions shown for one group. More are found by searching.
const SUGGESTED: usize = 8;
/// Plans a search finds at most.
const FOUND: usize = 40;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    pub customer_id: String,
    pub customer: String,
    pub county_fips: Option<String>,
    pub status: String,
    pub effective_date: Option<String>,
}

/// A plan a group can be linked to: one in the catalog, or one in CMS data that is added to the catalog first.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Candidate {
    pub plan_id: Option<String>,
    /// Contract, plan and segment of a CMS plan that isn't in the catalog yet.
    pub cms: Option<cms::Id>,
    pub year: Option<i64>,
    pub name: String,
    pub carrier: String,
    pub plan_type: String,
    pub score: i64,
    /// Whether the plan is sold in the county asked about. None when that can't be checked: no county was
    /// given, the year has no service areas, or the plan has no CMS ID or no listed service area.
    pub sold_here: Option<bool>,
    pub commission: Option<i64>,
    pub residual: Option<i64>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Group {
    pub key: String,
    pub carrier: String,
    pub product: String,
    pub plan_type: String,
    pub year: Option<i64>,
    /// The county every customer of the group has. None when they have no county, and one can be picked.
    pub county: Option<String>,
    /// The county in words, such as "Hamilton County, OH".
    pub county_name: Option<String>,
    /// Whether CMS data has service areas for the year. Without them, suggestions are not checked by county.
    pub area_known: bool,
    pub policies: Vec<Item>,
    pub candidates: Vec<Candidate>,
}

/// Words that say what kind of plan a product is. Printouts shorten them: LPPO, HMO POS, HMO SNP DE, HNR.
fn words(text: &str) -> BTreeSet<String> {
    let text = text.to_lowercase().replace("d-snp", "dsnp").replace("c-snp", "csnp").replace("i-snp", "isnp");
    let mut out = BTreeSet::new();
    for word in text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        let mapped: &[&str] = match word {
            w if w.ends_with("ppo") => &["ppo"],
            "dsnp" => &["snp", "dual"],
            "csnp" => &["snp", "chronic"],
            "isnp" => &["snp", "institutional"],
            "de" | "dual" => &["dual"],
            "hnr" | "honor" => &["honor"],
            "hmo" | "pos" | "snp" | "pdp" | "pffs" | "msa" | "rx" | "gold" | "plus" | "choice" | "value"
            | "premier" | "giveback" | "dental" | "premium" => &[word],
            _ => &[],
        };
        out.extend(mapped.iter().map(|w| (*w).to_owned()));
    }
    out
}

/// Words a plan can't have unless the product says so, because they change who it is for.
const SETS_APART: [&str; 6] = ["snp", "dual", "chronic", "institutional", "honor", "pos"];

/// How well a plan's name fits a printed product. Higher is better.
fn score(product: &str, name: &str) -> i64 {
    let plain = |t: &str| t.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect::<String>();
    if !product.trim().is_empty() && plain(product) == plain(name) {
        return 100;
    }
    let (want, have) = (words(product), words(name));
    let mut score = 0;
    for word in &want {
        score += if have.contains(word) { 3 } else { -2 };
    }
    for word in SETS_APART {
        if have.contains(word) && !want.contains(word) {
            score -= 3;
        }
    }
    score
}

/// The first word of a carrier, which a printout and CMS data share: "HUMANA" and "Humana Insurance Company".
fn carrier_word(carrier: &str) -> String {
    carrier.split_whitespace().next().unwrap_or_default().to_lowercase()
}

fn same_carrier(a: &str, b: &str) -> bool {
    let (a, b) = (carrier_word(a), carrier_word(b));
    !a.is_empty() && (a.starts_with(&b) || b.starts_with(&a))
}

/// The CMS kind of a plan type, when CMS data has plans of that type.
fn kind(type_name: &str) -> Option<&'static str> {
    let name = type_name.to_lowercase();
    if name.contains("drug") || name.contains("pdp") {
        Some("drug")
    } else if name.contains("advantage") {
        Some("advantage")
    } else {
        None
    }
}

fn year_of(row: &Row) -> Option<i64> {
    row["plan_year"]
        .as_i64()
        .or_else(|| row["effective_date"].as_str().and_then(|d| d.get(..4)?.parse().ok()))
}

fn text(row: &Row, field: &str) -> String {
    row[field].as_str().unwrap_or_default().to_owned()
}

/// Whether CMS data has service areas for a year.
fn area_known(db: &Connection, year: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM cms_area WHERE plan_year = ?1 LIMIT 1")?.exists([year])?)
}

/// The plans of a year that CMS data lists in one county.
struct Area {
    year: i64,
    here: BTreeSet<cms::Id>,
}

impl Area {
    /// None when there is no county or the year has no service areas, so nothing can be checked.
    fn load(db: &Connection, year: Option<i64>, county: Option<&str>) -> Result<Option<Self>> {
        let (Some(year), Some(county)) = (year, county.filter(|c| cms::county(c))) else { return Ok(None) };
        if !area_known(db, year)? {
            return Ok(None);
        }
        let here = db
            .prepare_cached(
                "SELECT contract, plan, segment FROM cms_area WHERE plan_year = ?1 AND county_fips = ?2",
            )?
            .query_map((year, county), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Some(Self { year, here }))
    }

    /// True when the plan is sold in the county, false when its service area leaves the county out, and
    /// None when CMS data lists no service area for it.
    fn sells(&self, db: &Connection, id: &cms::Id) -> Result<Option<bool>> {
        if self.here.contains(id) {
            return Ok(Some(true));
        }
        let listed = db
            .prepare_cached(
                "SELECT 1 FROM cms_area WHERE plan_year = ?1 AND contract = ?2 AND plan = ?3 AND segment = ?4",
            )?
            .exists((self.year, &id.0, &id.1, &id.2))?;
        Ok(listed.then_some(false))
    }
}

/// A catalog plan's CMS ID, when it has a whole one.
fn cms_id(plan: &Row) -> Option<cms::Id> {
    let part = |field: &str| plan[field].as_str().filter(|s| !s.is_empty());
    Some((
        cms::contract(part("cms_contract")?)?,
        cms::three_digits(part("cms_plan")?)?,
        cms::three_digits(part("cms_segment").unwrap_or("000"))?,
    ))
}

fn best_first(out: &mut [Candidate]) {
    let key = |c: &Candidate| (c.score, c.sold_here == Some(true), c.plan_id.is_some());
    out.sort_by(|a, b| key(b).cmp(&key(a)).then_with(|| a.name.cmp(&b.name)));
}

/// What to look for.
struct Wanted<'a> {
    year: Option<i64>,
    carrier: Option<&'a str>,
    plan_type: Option<&'a str>,
    product: &'a str,
    search: Option<&'a str>,
    /// Plans not sold in the area's county are kept too, marked as such.
    anywhere: bool,
    limit: usize,
}

/// Catalog and CMS plans for a year that match a carrier and plan type, or a text, best first. With an area,
/// only plans sold in its county are kept, unless `anywhere`. A catalog plan whose county can't be checked
/// stays. Every plan is scored before the list is cut.
fn candidates(db: &Connection, want: &Wanted, area: Option<&Area>) -> Result<Vec<Candidate>> {
    let day = today();
    let like = want.search.map(super::like);
    let only_here = area.is_some() && !want.anywhere;
    let catalog = rows(
        db,
        r"SELECT p.*, t.name AS type_name FROM plan p JOIN plan_type t ON t.id = p.plan_type_id
          WHERE p.deleted_at IS NULL AND (?1 IS NULL OR p.plan_year = ?1 OR p.plan_year IS NULL)
            AND (?2 IS NULL OR p.name LIKE ?2 ESCAPE '\' OR p.carrier LIKE ?2 ESCAPE '\')",
        (want.year, &like),
    )?;
    let mut out: Vec<Candidate> = vec![];
    let mut in_catalog: BTreeSet<cms::Id> = BTreeSet::new();
    for plan in &catalog {
        let id = cms_id(plan);
        if let Some(id) = &id {
            in_catalog.insert(id.clone());
        }
        if plans::retired(plan, day)
            || want.carrier.is_some_and(|c| !same_carrier(c, &text(plan, "carrier")))
            || want.plan_type.is_some_and(|t| !text(plan, "type_name").eq_ignore_ascii_case(t))
        {
            continue;
        }
        let sold_here = match (area, &id) {
            (Some(area), Some(id)) => area.sells(db, id)?,
            _ => None,
        };
        if only_here && sold_here == Some(false) {
            continue;
        }
        out.push(Candidate {
            plan_id: Some(text(plan, "id")),
            cms: None,
            year: plan["plan_year"].as_i64(),
            name: text(plan, "name"),
            carrier: text(plan, "carrier"),
            plan_type: text(plan, "type_name"),
            // A plan already in the catalog is a little more likely than one only in CMS data.
            score: score(want.product, &text(plan, "name")) + 1,
            sold_here,
            commission: plans::default_amount(plan, "default_commission").as_i64(),
            residual: plans::default_amount(plan, "default_residual").as_i64(),
        });
    }
    let wanted_kind = want.plan_type.map(kind);
    if let (Some(year), false) = (want.year, wanted_kind == Some(None)) {
        let first = want.carrier.map(|c| {
            let word = carrier_word(c).replace('\\', r"\\").replace('%', r"\%").replace('_', r"\_");
            format!("{word}%")
        });
        let types: BTreeMap<String, String> = rows(db, "SELECT id, name FROM plan_type", [])?
            .iter()
            .map(|r| (text(r, "id"), text(r, "name")))
            .collect();
        let found = rows(
            db,
            r"SELECT contract, plan, segment, name, carrier, kind FROM cms_plan WHERE plan_year = ?1
                AND (?2 IS NULL OR kind = ?2) AND (?3 IS NULL OR carrier LIKE ?3 ESCAPE '\')
                AND (?4 IS NULL OR name LIKE ?4 ESCAPE '\' OR carrier LIKE ?4 ESCAPE '\'
                    OR contract || '-' || plan || '-' || segment LIKE ?4 ESCAPE '\')",
            (year, wanted_kind.flatten(), first, &like),
        )?;
        for row in found {
            let id: cms::Id = (text(&row, "contract"), text(&row, "plan"), text(&row, "segment"));
            if in_catalog.contains(&id) {
                continue;
            }
            // A CMS plan is offered for a county only when its service area lists the county.
            let sold_here = match area {
                Some(area) if only_here => area.here.contains(&id).then_some(true),
                Some(area) => area.sells(db, &id)?,
                None => None,
            };
            if only_here && sold_here != Some(true) {
                continue;
            }
            out.push(Candidate {
                plan_id: None,
                cms: Some(id),
                year: Some(year),
                score: score(want.product, &text(&row, "name")),
                name: text(&row, "name"),
                carrier: text(&row, "carrier"),
                plan_type: types.get(cms::kind_type(&row["kind"])).cloned().unwrap_or_default(),
                sold_here,
                commission: None,
                residual: None,
            });
        }
    }
    best_first(&mut out);
    out.truncate(want.limit);
    Ok(out)
}

/// What the wizard asks for one group: suggestions for its carrier and plan type when `text` is empty, or
/// any plan of the year with the text. With a county, only plans sold there, unless `anywhere`.
#[derive(Deserialize, Debug, Clone, Default)]
pub struct Ask {
    pub year: Option<i64>,
    pub carrier: String,
    pub plan_type: String,
    pub product: String,
    pub county: Option<String>,
    pub text: String,
    #[serde(default)]
    pub anywhere: bool,
}

/// A county code that the county list and CMS data both know.
fn check_county(county: &str) -> Result<()> {
    if !cms::county(county) || !counties::known(county) {
        return invalid("county", Reason::NotAllowed);
    }
    Ok(())
}

/// Plans for one group, best first. See `Ask`.
pub fn suggest(db: &Connection, ask: &Ask) -> Result<Vec<Candidate>> {
    if let Some(county) = ask.county.as_deref().filter(|c| !c.is_empty()) {
        check_county(county)?;
    }
    suggestions(db, ask)
}

/// `suggest` for a county that is already stored, so an old code the list no longer knows doesn't fail.
fn suggestions(db: &Connection, ask: &Ask) -> Result<Vec<Candidate>> {
    let area = Area::load(db, ask.year, ask.county.as_deref())?;
    let words = ask.text.trim();
    let want = if words.is_empty() {
        Wanted {
            year: ask.year,
            carrier: Some(ask.carrier.as_str()).filter(|c| !c.is_empty()),
            plan_type: Some(ask.plan_type.as_str()).filter(|t| !t.is_empty() && *t != "Not set"),
            product: &ask.product,
            search: None,
            anywhere: false,
            limit: SUGGESTED,
        }
    } else if words.chars().count() < 2 {
        return Ok(vec![]);
    } else {
        Wanted {
            year: ask.year,
            carrier: None,
            plan_type: None,
            product: words,
            search: Some(words),
            anywhere: ask.anywhere,
            limit: FOUND,
        }
    };
    candidates(db, &want, area.as_ref())
}

/// Policies without a catalog plan, grouped by what they print and the customer's county, with the plans
/// that fit each group best.
pub fn groups(db: &Connection) -> Result<Vec<Group>> {
    let found = rows(
        db,
        "SELECT p.id, p.customer_id, c.name AS customer, c.county_fips, p.status, p.effective_date, p.carrier,
            p.plan_name, p.plan_type, p.plan_year
         FROM policy p JOIN customer c ON c.id = p.customer_id AND c.deleted_at IS NULL
         WHERE p.deleted_at IS NULL AND p.plan_id IS NULL
         ORDER BY p.carrier COLLATE NOCASE, p.plan_name COLLATE NOCASE, c.name COLLATE NOCASE",
        [],
    )?;
    let mut by: BTreeMap<String, Group> = BTreeMap::new();
    for row in found {
        let year = year_of(&row);
        let (carrier, product, plan_type) =
            (text(&row, "carrier"), text(&row, "plan_name"), text(&row, "plan_type"));
        let county = row["county_fips"].as_str().filter(|c| !c.is_empty()).map(str::to_owned);
        let key = format!(
            "{}|{}|{}|{}|{}",
            carrier.to_lowercase(),
            product.to_lowercase(),
            plan_type.to_lowercase(),
            year.map(|y| y.to_string()).unwrap_or_default(),
            county.as_deref().unwrap_or_default(),
        );
        let group = by.entry(key.clone()).or_insert_with(|| Group {
            key,
            carrier,
            product,
            plan_type,
            year,
            county_name: county.as_deref().map(cms::compare::county_text),
            county: county.clone(),
            area_known: false,
            policies: vec![],
            candidates: vec![],
        });
        group.policies.push(Item {
            id: text(&row, "id"),
            customer_id: text(&row, "customer_id"),
            customer: text(&row, "customer"),
            county_fips: county,
            status: text(&row, "status"),
            effective_date: row["effective_date"].as_str().map(str::to_owned),
        });
    }
    let mut out: Vec<Group> = by.into_values().collect();
    for group in &mut out {
        group.area_known = match group.year {
            Some(year) => area_known(db, year)?,
            None => false,
        };
        let ask = Ask {
            year: group.year,
            carrier: group.carrier.clone(),
            plan_type: group.plan_type.clone(),
            product: group.product.clone(),
            county: group.county.clone(),
            ..Ask::default()
        };
        group.candidates = suggestions(db, &ask)?;
    }
    // The biggest groups save the most work.
    out.sort_by(|a, b| b.policies.len().cmp(&a.policies.len()).then_with(|| a.key.cmp(&b.key)));
    Ok(out)
}

/// A plan for some policies: a catalog plan, or a CMS plan that is added to the catalog.
#[derive(Deserialize, Debug, Clone)]
pub struct Choice {
    pub policies: Vec<String>,
    pub plan_id: Option<String>,
    pub cms: Option<(i64, String, String, String)>,
    /// A county to save on the customers of these policies who have none. Others keep theirs.
    #[serde(default)]
    pub county: Option<String>,
}

/// Links each chosen policy to its plan in one undoable step. The policy takes the plan's name, carrier, type
/// and year, and the plan's amounts where its own are unknown. A policy that has a plan already is refused.
/// A choice's county is saved first on customers without one, so the plan is checked against it.
pub fn link(db: &mut Connection, choices: &[Choice]) -> Result<Receipt> {
    if choices.iter().all(|c| c.policies.is_empty()) {
        return invalid("policies", Reason::Required);
    }
    for county in choices.iter().filter_map(|c| c.county.as_deref()) {
        check_county(county)?;
    }
    let batch = Batch::begin(db, "Link policies to plans")?;
    let mut seen = BTreeSet::new();
    for choice in choices.iter().filter(|c| !c.policies.is_empty()) {
        let plan = match (&choice.plan_id, &choice.cms) {
            (Some(id), None) => id.clone(),
            (None, Some((year, contract, plan, segment))) => {
                cms::catalog_plan(&batch, *year, &(contract.clone(), plan.clone(), segment.clone()))?.0
            }
            _ => return invalid("plan_id", Reason::Required),
        };
        for id in &choice.policies {
            if !seen.insert(id.clone()) {
                return invalid("policies", Reason::NotAllowed);
            }
            if let Some(county) = &choice.county {
                place(&batch, id, county)?;
            }
            link_one(&batch, id, &plan)?;
        }
    }
    batch.commit(None)
}

/// Saves the county on the policy's customer when the customer has none.
fn place(batch: &Batch, policy: &str, county: &str) -> Result<()> {
    let customer = text(&live(&batch.tx, "policy", policy)?, "customer_id");
    if live(&batch.tx, "customer", &customer)?["county_fips"].is_null() {
        customers::save_in(batch, Some(customer), row! { "county_fips" => county }, None, None)?;
    }
    Ok(())
}

fn link_one(batch: &Batch, id: &str, plan: &str) -> Result<()> {
    let before = live(&batch.tx, "policy", id)?;
    if !before["plan_id"].is_null() {
        return Err(AppError::Conflict);
    }
    let customer = text(&before, "customer_id");
    let (plan_row, mut patch) = policies::take_plan(batch, plan, &customer, Some(REASON))?;
    let county = live(&batch.tx, "customer", &customer)?["county_fips"].as_str().map(str::to_owned);
    let found = matching::match_plan(&batch.tx, &plan_row, county.as_deref(), today())?;
    if found.state != "available" && before["unmatched_reason"].is_null() {
        patch.insert("unmatched_reason".into(), REASON.into());
    }
    // The plan's year is the one to compare with, unless the plan has none.
    if patch.get("plan_year").is_none_or(Value::is_null) {
        patch.insert("plan_year".into(), before["plan_year"].clone());
    }
    if before["commission"].is_null() {
        patch.insert("commission".into(), plans::default_amount(&plan_row, "default_commission"));
    }
    let residual = policies::original_residual(batch, id)?;
    if residual.as_ref().is_none_or(|r| r["amount"].is_null()) {
        let amount = plans::default_amount(&plan_row, "default_residual");
        if !amount.is_null() {
            policies::set_residual(batch, id, super::money::ORIGINAL_MONTH, amount)?;
        }
    }
    patch.retain(|k, v| before.get(k) != Some(v));
    batch.update("policy", id, &patch, None)?;
    Ok(())
}

#[tauri::command]
pub async fn link_groups(shared: App<'_>) -> Result<Vec<Group>> {
    read(&shared, groups).await
}

#[tauri::command]
pub async fn link_suggest(shared: App<'_>, ask: Ask) -> Result<Vec<Candidate>> {
    read(&shared, move |db| suggest(db, &ask)).await
}

#[tauri::command]
pub async fn link_plans(shared: App<'_>, choices: Vec<Choice>) -> Result<Receipt> {
    write(&shared, move |db| link(db, &choices)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{customers, policies::Printed, undo},
        row,
        vault::db::memory,
    };

    /// Hamilton County sells Choice PPO and Honor. Warren County sells Gold Plus and its SNP. Ann lives in
    /// Hamilton, Cal in Warren, and Bea has no county.
    fn setup() -> (Connection, [String; 4]) {
        let mut db = memory();
        db.execute_batch(
            "INSERT INTO cms_dataset (plan_year, source, release, imported_at) VALUES (2027, 'plans.csv', 'October', unixepoch());
             INSERT INTO cms_plan VALUES
                (2027, 'H0001', '001', '000', 'Humana Choice PPO (PPO)', 'Humana Insurance Company', 'advantage', 0),
                (2027, 'H0001', '002', '000', 'Humana Gold Plus (HMO-POS)', 'Humana Insurance Company', 'advantage', 0),
                (2027, 'H0001', '003', '000', 'Humana Gold Plus SNP-DE (HMO D-SNP)', 'Humana Insurance Company', 'advantage', 0),
                (2027, 'H0001', '004', '000', 'Humana Honor (PPO)', 'Humana Insurance Company', 'advantage', 0),
                (2027, 'H0002', '001', '000', 'Other Value (PPO)', 'Other Health', 'advantage', 0);
             INSERT INTO cms_area VALUES (2027, 'H0001', '001', '000', '39061'), (2027, 'H0001', '004', '000', '39061'),
                (2027, 'H0001', '002', '000', '39165'), (2027, 'H0001', '003', '000', '39165');",
        )
        .unwrap();
        let person = |db: &mut Connection, name: &str, county: Option<&str>| {
            let mut patch = row! { "name" => name };
            if let Some(county) = county {
                patch.insert("county_fips".into(), county.into());
            }
            customers::save(db, None, patch, None, None).unwrap().id.unwrap()
        };
        let ann = person(&mut db, "Ann Lark", Some("39061"));
        let bea = person(&mut db, "Bea Lark", None);
        let cal = person(&mut db, "Cal Wren", Some("39165"));
        let batch = Batch::begin(&mut db, "Scan").unwrap();
        let printed = |product: &str| Printed {
            carrier: "HUMANA".into(),
            product: product.into(),
            plan_type: "Medicare Advantage".into(),
            effective: Some("2027-01-01".into()),
            status: "active".into(),
            ..Printed::default()
        };
        let ids = [
            policies::create_printed(&batch, &ann, &printed("LPPO")).unwrap(),
            policies::create_printed(&batch, &bea, &printed("LPPO")).unwrap(),
            policies::create_printed(&batch, &bea, &printed("HMO POS")).unwrap(),
            policies::create_printed(&batch, &cal, &printed("LPPO")).unwrap(),
        ];
        batch.commit(None).unwrap();
        (db, ids)
    }

    fn group<'a>(all: &'a [Group], product: &str, county: Option<&str>) -> &'a Group {
        all.iter().find(|g| g.product == product && g.county.as_deref() == county).unwrap()
    }

    /// The county of a policy's customer.
    fn county(db: &Connection, policy: &str) -> Value {
        let customer = text(&live(db, "policy", policy).unwrap(), "customer_id");
        live(db, "customer", &customer).unwrap()["county_fips"].clone()
    }

    fn names(found: &[Candidate]) -> Vec<&str> {
        found.iter().map(|c| c.name.as_str()).collect()
    }

    fn ask(county: Option<&str>, text: &str, anywhere: bool) -> Ask {
        Ask {
            year: Some(2027),
            carrier: "HUMANA".into(),
            plan_type: "Medicare Advantage".into(),
            product: "LPPO".into(),
            county: county.map(str::to_owned),
            text: text.into(),
            anywhere,
        }
    }

    #[test]
    fn short_product_names_are_offered_the_plans_they_stand_for() {
        assert!(score("LPPO", "Humana Choice PPO (PPO)") > score("LPPO", "Humana Honor (PPO)"));
        assert!(
            score("HMO POS", "Humana Gold Plus (HMO-POS)")
                > score("HMO POS", "Humana Gold Plus SNP-DE (HMO D-SNP)")
        );
        assert!(
            score("HMO SNP DE", "Humana Gold Plus SNP-DE (HMO D-SNP)")
                > score("HMO SNP DE", "Humana Gold Plus (HMO-POS)")
        );
        assert!(score("LPPO HNR", "Humana Honor (PPO)") > score("LPPO HNR", "Humana Choice PPO (PPO)"));
    }

    #[test]
    fn policies_are_grouped_by_product_and_county_and_offered_plans_sold_there() {
        let (db, _) = setup();
        let all = groups(&db).unwrap();
        assert_eq!(all.len(), 4, "LPPO in two counties and without one, and HMO POS without one");
        let hamilton = group(&all, "LPPO", Some("39061"));
        assert_eq!(
            (hamilton.county_name.as_deref(), hamilton.area_known, hamilton.policies.len()),
            (Some("Hamilton County, OH"), true, 1)
        );
        let best = &hamilton.candidates[0];
        assert_eq!(
            (best.name.as_str(), best.cms.is_some(), best.sold_here),
            ("Humana Choice PPO (PPO)", true, Some(true))
        );
        assert!(hamilton.candidates.iter().all(|c| c.sold_here == Some(true)));
        assert!(!names(&hamilton.candidates).contains(&"Humana Gold Plus (HMO-POS)"), "sold only in Warren");
        assert!(
            hamilton.candidates.iter().all(|c| c.carrier.starts_with("Humana")),
            "another carrier is not offered"
        );

        let warren = group(&all, "LPPO", Some("39165"));
        assert_ne!(warren.key, hamilton.key);
        assert!(!names(&warren.candidates).contains(&"Humana Choice PPO (PPO)"), "sold only in Hamilton");
        assert!(names(&warren.candidates).contains(&"Humana Gold Plus (HMO-POS)"));

        let nowhere = group(&all, "LPPO", None);
        assert_eq!((nowhere.county_name.as_deref(), nowhere.area_known), (None, true));
        assert_eq!(nowhere.candidates[0].name, "Humana Choice PPO (PPO)");
        assert!(nowhere.candidates.iter().all(|c| c.sold_here.is_none()), "no county to check");

        db.execute("DELETE FROM cms_area", []).unwrap();
        let all = groups(&db).unwrap();
        let hamilton = group(&all, "LPPO", Some("39061"));
        assert!(!hamilton.area_known);
        assert!(names(&hamilton.candidates).contains(&"Humana Gold Plus (HMO-POS)"), "nothing to check by");
    }

    #[test]
    fn a_picked_county_suggests_its_plans_and_search_can_reach_past_it() {
        let (mut db, _) = setup();
        let own = row! {
            "name" => "Humana Saver (PPO)", "plan_type_id" => "pt-advantage", "carrier" => "Humana", "plan_year" => 2027,
        };
        plans::save(&mut db, None, own, None, false).unwrap();
        let warren = suggest(&db, &ask(Some("39165"), "", false)).unwrap();
        assert!(names(&warren).contains(&"Humana Gold Plus (HMO-POS)"));
        assert!(!names(&warren).contains(&"Humana Choice PPO (PPO)"));
        let saver = warren.iter().find(|c| c.name == "Humana Saver (PPO)").unwrap();
        assert_eq!(saver.sold_here, None, "a catalog plan without a CMS ID can't be checked, so it stays");

        let honor = suggest(&db, &ask(Some("39061"), "honor", false)).unwrap();
        assert_eq!((honor[0].name.as_str(), honor[0].sold_here), ("Humana Honor (PPO)", Some(true)));
        assert!(suggest(&db, &ask(Some("39165"), "honor", false)).unwrap().is_empty());
        let anywhere = suggest(&db, &ask(Some("39165"), "honor", true)).unwrap();
        assert_eq!((anywhere[0].name.as_str(), anywhere[0].sold_here), ("Humana Honor (PPO)", Some(false)));
        assert!(suggest(&db, &ask(None, "h", false)).unwrap().is_empty());
        assert!(suggest(&db, &ask(Some("39000"), "", false)).is_err(), "not a county");
        assert!(suggest(&db, &ask(Some("99999"), "", false)).is_err(), "not a known county");
    }

    #[test]
    fn linking_saves_a_picked_county_on_customers_without_one_in_one_undoable_step() {
        let (mut db, [ann, bea, pos, cal]) = setup();
        let catalog = row! {
            "name" => "Humana Gold Plus (HMO-POS)", "plan_type_id" => "pt-advantage", "carrier" => "Humana",
            "plan_year" => 2027, "cms_contract" => "H0001", "cms_plan" => "002",
            "default_commission" => 60000, "default_residual" => 2500,
        };
        let own = plans::save(&mut db, None, catalog, None, false).unwrap().id.unwrap();
        let hmo = groups(&db).unwrap().into_iter().find(|g| g.product == "HMO POS").unwrap();
        assert_eq!(
            hmo.candidates[0].plan_id.as_deref(),
            Some(own.as_str()),
            "the catalog plan is not offered twice"
        );
        assert!(hmo.candidates.iter().all(|c| c.name != "Humana Gold Plus (HMO-POS)" || c.plan_id.is_some()));

        let choices = [
            Choice {
                policies: vec![ann.clone(), bea.clone(), cal.clone()],
                plan_id: None,
                cms: Some((2027, "H0001".into(), "001".into(), "000".into())),
                county: Some("39061".into()),
            },
            Choice { policies: vec![pos.clone()], plan_id: Some(own.clone()), cms: None, county: None },
        ];
        let receipt = link(&mut db, &choices).unwrap();
        assert!(groups(&db).unwrap().is_empty());
        let policy = |id: &str| live(&db, "policy", id).unwrap();
        assert_eq!(policy(&ann)["plan_name"], "Humana Choice PPO (PPO)");
        assert_eq!(policy(&ann)["plan_year"], 2027);
        assert_eq!(county(&db, &bea), "39061", "Bea had no county");
        assert_eq!(county(&db, &cal), "39165", "Cal keeps the county he has");
        assert!(policy(&ann)["unmatched_reason"].is_null(), "sold in Ann's county");
        assert!(policy(&bea)["unmatched_reason"].is_null(), "sold in the county saved for Bea");
        assert_eq!(policy(&cal)["unmatched_reason"], REASON, "not sold in Cal's county");
        assert_eq!(policy(&pos)["unmatched_reason"], REASON, "Gold Plus is not sold in Bea's new county");
        assert_eq!(policy(&pos)["commission"], 60000);
        let residual = rows(&db, "SELECT amount FROM policy_residual WHERE policy_id = ?1", [&pos]).unwrap();
        assert_eq!(residual[0]["amount"], 2500);
        assert_eq!(
            link(&mut db, &choices[1..]).unwrap_err(),
            AppError::Conflict,
            "a linked policy is refused"
        );

        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(groups(&db).unwrap().len(), 4);
        assert!(county(&db, &bea).is_null(), "the saved county goes with the undo");
        assert_eq!(county(&db, &cal), "39165");
        let added = rows(&db, "SELECT id FROM plan WHERE deleted_at IS NULL", []).unwrap();
        assert_eq!(added.len(), 1, "the plan added from CMS data goes with the undo");
    }

    /// The policy list links its selection this way: one catalog plan for policies of several customers.
    #[test]
    fn policies_of_several_customers_link_to_one_catalog_plan_in_one_step_that_undoes_them_all() {
        let (mut db, ids) = setup();
        let catalog = row! {
            "name" => "Humana Choice PPO (PPO)", "plan_type_id" => "pt-advantage", "carrier" => "Humana",
            "plan_year" => 2027, "default_commission" => 61000, "default_residual" => 2400,
        };
        let plan = plans::save(&mut db, None, catalog, None, false).unwrap().id.unwrap();
        let policy = |db: &Connection, id: &str| live(db, "policy", id).unwrap();
        let before: Vec<Row> = ids.iter().map(|id| policy(&db, id)).collect();
        let changes = |db: &Connection| rows(db, "SELECT DISTINCT batch FROM change", []).unwrap().len();
        let earlier = changes(&db);

        let choice = Choice { policies: ids.to_vec(), plan_id: Some(plan.clone()), cms: None, county: None };
        let receipt = link(&mut db, &[choice]).unwrap();
        assert_eq!(changes(&db), earlier + 1, "every policy changes in one batch");
        for id in &ids {
            let after = policy(&db, id);
            assert_eq!(
                (after["plan_id"].as_str(), &after["commission"]),
                (Some(plan.as_str()), &Value::from(61000))
            );
        }
        let residuals =
            rows(&db, "SELECT DISTINCT policy_id FROM policy_residual WHERE amount = 2400", []).unwrap();
        assert_eq!(residuals.len(), ids.len());

        undo(&mut db, &receipt.batch).unwrap();
        for (id, was) in ids.iter().zip(&before) {
            let now = policy(&db, id);
            for field in ["plan_id", "plan_name", "carrier", "plan_year", "commission", "unmatched_reason"] {
                assert_eq!(now[field], was[field], "{field} of {id} is back");
            }
        }
        let left = rows(&db, "SELECT id FROM policy_residual WHERE amount = 2400 AND deleted_at IS NULL", [])
            .unwrap();
        assert!(left.is_empty(), "the plan's residuals go with the undo");
    }

    #[test]
    fn a_policy_can_be_chosen_only_once_and_a_bad_county_is_refused() {
        let (mut db, [ann, ..]) = setup();
        let choice = |policies: Vec<String>, county: Option<&str>| Choice {
            policies,
            plan_id: None,
            cms: Some((2027, "H0001".into(), "001".into(), "000".into())),
            county: county.map(str::to_owned),
        };
        assert!(link(&mut db, &[choice(vec![ann.clone(), ann.clone()], None)]).is_err());
        assert!(link(&mut db, &[choice(vec![ann.clone()], Some("39000"))]).is_err());
        assert!(live(&db, "policy", &ann).unwrap()["plan_id"].is_null());
    }

    #[test]
    fn a_plan_type_stand_in_estimates_a_policy_until_it_has_amounts() {
        let (mut db, [ann, ..]) = setup();
        let set = row! { "stand_in_commission" => 50000, "stand_in_residual" => 2000 };
        crate::records::plan_types::save(&mut db, Some("pt-advantage".into()), set, None).unwrap();
        let loaded = super::super::money::load(&db).unwrap();
        let mine = loaded.iter().find(|p| p.id == ann).unwrap();
        assert_eq!(
            (mine.commission, mine.commission_stand_in, mine.residual_stand_in),
            (None, Some(50000), Some(2000))
        );
        assert_eq!(mine.commission_or_estimate(), (Some(50000), true));
        let plan = row! {
            "name" => "Humana Choice PPO (PPO)", "plan_type_id" => "pt-advantage", "carrier" => "Humana",
            "plan_year" => 2027, "default_commission" => 61000,
        };
        let plan = plans::save(&mut db, None, plan, None, false).unwrap().id.unwrap();
        link(
            &mut db,
            &[Choice { policies: vec![ann.clone()], plan_id: Some(plan), cms: None, county: None }],
        )
        .unwrap();
        let loaded = super::super::money::load(&db).unwrap();
        let mine = loaded.iter().find(|p| p.id == ann).unwrap();
        assert_eq!(
            mine.commission_or_estimate(),
            (Some(61000), false),
            "the plan's amount is the policy's own now"
        );
        assert_eq!(
            mine.residual_stand_in,
            Some(2000),
            "the plan has no residual, so the type's stand-in stays"
        );
    }

    #[test]
    fn many_plans_of_one_carrier_never_crowd_out_the_one_that_fits() {
        let (db, _) = setup();
        let tx = db.unchecked_transaction().unwrap();
        for n in 0..2100 {
            tx.execute(
                "INSERT INTO cms_plan VALUES (2027, 'H0009', ?1, '000', ?2, 'Humana Insurance Company', 'advantage', 0)",
                (format!("{n:03}"), format!("Humana Basic {n:04} (HMO)")),
            )
            .unwrap();
        }
        tx.commit().unwrap();
        let lppo = groups(&db).unwrap().into_iter().find(|g| g.product == "LPPO").unwrap();
        assert_eq!(lppo.candidates[0].name, "Humana Choice PPO (PPO)");
    }

    #[test]
    fn a_renamed_type_keeps_its_stand_in_and_an_unconfirmed_amount_stays_missing() {
        let (mut db, [ann, bea, ..]) = setup();
        let set = row! { "stand_in_commission" => 50000 };
        crate::records::plan_types::save(&mut db, Some("pt-advantage".into()), set, None).unwrap();
        let plan = row! { "name" => "Humana Choice PPO (PPO)", "plan_type_id" => "pt-advantage", "carrier" => "Humana", "plan_year" => 2027 };
        let plan = plans::save(&mut db, None, plan, None, false).unwrap().id.unwrap();
        link(
            &mut db,
            &[Choice { policies: vec![ann.clone()], plan_id: Some(plan), cms: None, county: None }],
        )
        .unwrap();
        crate::records::plan_types::save(&mut db, Some("pt-advantage".into()), row! { "name" => "MA" }, None)
            .unwrap();
        let estimate = |db: &Connection, id: &str| {
            super::super::money::load(db)
                .unwrap()
                .into_iter()
                .find(|p| p.id == id)
                .unwrap()
                .commission_or_estimate()
        };
        assert_eq!(estimate(&db, &ann), (Some(50000), true), "found through the plan");
        db.execute(
            "UPDATE policy SET commission = 61000, review = '[\"commission_unverified\"]' WHERE id = ?1",
            [&bea],
        )
        .unwrap();
        assert_eq!(estimate(&db, &bea), (None, false), "an unconfirmed amount of its own is not replaced");
    }
}
