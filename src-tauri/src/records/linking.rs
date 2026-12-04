//! Links policies that have no catalog plan, such as those a printout added with a short product name, to
//! a plan in bulk. Policies that print the same product are offered together, with the plans that fit best.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Batch, Receipt, Row, cms, live, matching, plans, policies, rows, today};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
};

/// Why a linked plan can't be confirmed for the customer's county. A plan is still linked, as the paper said.
pub const REASON: &str = "Linked to a plan from the policy's product";
/// Suggestions shown for one group. More are found by searching.
const SUGGESTED: usize = 8;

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
    /// Policies of the group whose customer's county the plan serves. Only customers with a county count.
    pub sold_in: usize,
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
    pub policies: Vec<Item>,
    /// Policies whose customer has a county, so that where a plan is sold can be checked.
    pub with_county: usize,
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

/// Policies of the group whose county the CMS plan serves, from the counties and how many policies each has.
fn sold_in(db: &Connection, year: i64, id: &cms::Id, counties: &BTreeMap<String, usize>) -> Result<usize> {
    let mut query = db.prepare_cached(
        "SELECT 1 FROM cms_area WHERE plan_year = ?1 AND contract = ?2 AND plan = ?3 AND segment = ?4
         AND county_fips = ?5",
    )?;
    let mut count = 0;
    for (county, policies) in counties {
        if query.exists((year, &id.0, &id.1, &id.2, county))? {
            count += policies;
        }
    }
    Ok(count)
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

fn best_first(out: &mut [(Candidate, Option<(i64, cms::Id)>)]) {
    out.sort_by(|(a, _), (b, _)| {
        (b.score, b.sold_in, b.plan_id.is_some())
            .cmp(&(a.score, a.sold_in, a.plan_id.is_some()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Catalog and CMS plans for a year that match a carrier and plan type, or a text, best first. Every plan is
/// scored by its name; where it is sold is looked up only for the best ones.
#[allow(clippy::too_many_arguments)]
fn candidates(
    db: &Connection,
    year: Option<i64>,
    carrier: Option<&str>,
    plan_type: Option<&str>,
    product: &str,
    search: Option<&str>,
    counties: &BTreeMap<String, usize>,
    limit: usize,
) -> Result<Vec<Candidate>> {
    let day = today();
    let like = search.map(super::like);
    let catalog = rows(
        db,
        r"SELECT p.*, t.name AS type_name FROM plan p JOIN plan_type t ON t.id = p.plan_type_id
          WHERE p.deleted_at IS NULL AND (?1 IS NULL OR p.plan_year = ?1 OR p.plan_year IS NULL)
            AND (?2 IS NULL OR p.name LIKE ?2 ESCAPE '\' OR p.carrier LIKE ?2 ESCAPE '\')",
        (year, &like),
    )?;
    let mut out: Vec<(Candidate, Option<(i64, cms::Id)>)> = vec![];
    let mut in_catalog: BTreeSet<cms::Id> = BTreeSet::new();
    for plan in &catalog {
        let id = cms_id(plan);
        if let Some(id) = &id {
            in_catalog.insert(id.clone());
        }
        if plans::retired(plan, day)
            || carrier.is_some_and(|c| !same_carrier(c, &text(plan, "carrier")))
            || plan_type.is_some_and(|t| !text(plan, "type_name").eq_ignore_ascii_case(t))
        {
            continue;
        }
        let place = id.zip(plan["plan_year"].as_i64()).map(|(id, year)| (year, id));
        let candidate = Candidate {
            plan_id: Some(text(plan, "id")),
            cms: None,
            year: plan["plan_year"].as_i64(),
            name: text(plan, "name"),
            carrier: text(plan, "carrier"),
            plan_type: text(plan, "type_name"),
            // A plan already in the catalog is a little more likely than one only in CMS data.
            score: score(product, &text(plan, "name")) + 1,
            sold_in: 0,
            commission: plans::default_amount(plan, "default_commission").as_i64(),
            residual: plans::default_amount(plan, "default_residual").as_i64(),
        };
        out.push((candidate, place));
    }
    let wanted_kind = plan_type.map(kind);
    if let (Some(year), false) = (year, wanted_kind == Some(None)) {
        let first = carrier.map(|c| {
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
            let candidate = Candidate {
                plan_id: None,
                cms: Some(id.clone()),
                year: Some(year),
                score: score(product, &text(&row, "name")),
                name: text(&row, "name"),
                carrier: text(&row, "carrier"),
                plan_type: types.get(cms::kind_type(&row["kind"])).cloned().unwrap_or_default(),
                sold_in: 0,
                commission: None,
                residual: None,
            };
            out.push((candidate, Some((year, id))));
        }
    }
    best_first(&mut out);
    // Where a plan is sold can lift one among those that fit about as well.
    out.truncate(limit * 3);
    if !counties.is_empty() {
        for (candidate, place) in &mut out {
            if let Some((year, id)) = place {
                candidate.sold_in = sold_in(db, *year, id, counties)?;
            }
        }
        best_first(&mut out);
    }
    out.truncate(limit);
    Ok(out.into_iter().map(|(c, _)| c).collect())
}

/// Policies without a catalog plan, grouped by what they print, with the plans that fit each group best.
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
        let key = format!(
            "{}|{}|{}|{}",
            carrier.to_lowercase(),
            product.to_lowercase(),
            plan_type.to_lowercase(),
            year.map(|y| y.to_string()).unwrap_or_default()
        );
        let group = by.entry(key.clone()).or_insert_with(|| Group {
            key,
            carrier,
            product,
            plan_type,
            year,
            policies: vec![],
            with_county: 0,
            candidates: vec![],
        });
        let county = row["county_fips"].as_str().map(str::to_owned);
        group.with_county += usize::from(county.is_some());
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
        let mut counties: BTreeMap<String, usize> = BTreeMap::new();
        for county in group.policies.iter().filter_map(|p| p.county_fips.clone()) {
            *counties.entry(county).or_default() += 1;
        }
        group.candidates = candidates(
            db,
            group.year,
            Some(&group.carrier).filter(|c| !c.is_empty()).map(String::as_str),
            Some(&group.plan_type).filter(|t| !t.is_empty() && *t != "Not set").map(String::as_str),
            &group.product,
            None,
            &counties,
            SUGGESTED,
        )?;
    }
    // The biggest groups save the most work.
    out.sort_by(|a, b| b.policies.len().cmp(&a.policies.len()).then_with(|| a.key.cmp(&b.key)));
    Ok(out)
}

/// Plans of a year whose name, carrier or CMS ID has the text, for a choice that the suggestions missed.
pub fn search(db: &Connection, year: Option<i64>, text: &str, policies: &[String]) -> Result<Vec<Candidate>> {
    if text.trim().chars().count() < 2 {
        return Ok(vec![]);
    }
    let mut counties: BTreeMap<String, usize> = BTreeMap::new();
    for id in policies {
        let found = rows(
            db,
            "SELECT c.county_fips FROM policy p JOIN customer c ON c.id = p.customer_id WHERE p.id = ?1",
            [id],
        )?;
        for county in found.iter().filter_map(|r| r["county_fips"].as_str()) {
            *counties.entry(county.to_owned()).or_default() += 1;
        }
    }
    candidates(db, year, None, None, text, Some(text), &counties, 40)
}

/// A plan for some policies: a catalog plan, or a CMS plan that is added to the catalog.
#[derive(Deserialize, Debug, Clone)]
pub struct Choice {
    pub policies: Vec<String>,
    pub plan_id: Option<String>,
    pub cms: Option<(i64, String, String, String)>,
}

/// Links each chosen policy to its plan in one undoable step. The policy takes the plan's name, carrier, type
/// and year, and the plan's amounts where its own are unknown. A policy that has a plan already is refused.
pub fn link(db: &mut Connection, choices: &[Choice]) -> Result<Receipt> {
    if choices.iter().all(|c| c.policies.is_empty()) {
        return invalid("policies", Reason::Required);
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
            link_one(&batch, id, &plan)?;
        }
    }
    batch.commit(None)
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
pub async fn link_search(
    shared: App<'_>,
    year: Option<i64>,
    text: String,
    policies: Vec<String>,
) -> Result<Vec<Candidate>> {
    read(&shared, move |db| search(db, year, &text, &policies)).await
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

    fn setup() -> (Connection, [String; 3]) {
        let mut db = memory();
        db.execute_batch(
            "INSERT INTO cms_dataset (plan_year, source, release, imported_at) VALUES (2027, 'plans.csv', 'October', unixepoch());
             INSERT INTO cms_plan VALUES
                (2027, 'H0001', '001', '000', 'Humana Choice PPO (PPO)', 'Humana Insurance Company', 'advantage', 0),
                (2027, 'H0001', '002', '000', 'Humana Gold Plus (HMO-POS)', 'Humana Insurance Company', 'advantage', 0),
                (2027, 'H0001', '003', '000', 'Humana Gold Plus SNP-DE (HMO D-SNP)', 'Humana Insurance Company', 'advantage', 0),
                (2027, 'H0001', '004', '000', 'Humana Honor (PPO)', 'Humana Insurance Company', 'advantage', 0),
                (2027, 'H0002', '001', '000', 'Other Value (PPO)', 'Other Health', 'advantage', 0);
             INSERT INTO cms_area VALUES (2027, 'H0001', '001', '000', '39061'), (2027, 'H0001', '004', '000', '39061');",
        )
        .unwrap();
        let ann = customers::save(
            &mut db,
            None,
            row! { "name" => "Ann Lark", "zip" => "45202", "county_fips" => "39061" },
            None,
            None,
        )
        .unwrap()
        .id
        .unwrap();
        let bea =
            customers::save(&mut db, None, row! { "name" => "Bea Lark" }, None, None).unwrap().id.unwrap();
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
        ];
        batch.commit(None).unwrap();
        (db, ids)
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
    fn policies_are_grouped_by_product_and_linked_in_one_undoable_step() {
        let (mut db, [ann, bea, pos]) = setup();
        let mut catalog = row! {
            "name" => "Humana Gold Plus (HMO-POS)", "plan_type_id" => "pt-advantage", "carrier" => "Humana",
            "plan_year" => 2027, "cms_contract" => "H0001", "cms_plan" => "002",
            "default_commission" => 60000, "default_residual" => 2500,
        };
        let own = plans::save(&mut db, None, std::mem::take(&mut catalog), None, false).unwrap().id.unwrap();
        let all = groups(&db).unwrap();
        assert_eq!(all.len(), 2);
        let lppo = &all[0];
        assert_eq!(
            (lppo.product.as_str(), lppo.year, lppo.policies.len(), lppo.with_county),
            ("LPPO", Some(2027), 2, 1)
        );
        let best = &lppo.candidates[0];
        assert_eq!(
            (best.name.as_str(), best.cms.is_some(), best.sold_in),
            ("Humana Choice PPO (PPO)", true, 1)
        );
        assert!(
            lppo.candidates.iter().all(|c| c.carrier.starts_with("Humana")),
            "another carrier is not offered"
        );
        let hmo = &all[1];
        assert_eq!(
            hmo.candidates[0].plan_id.as_deref(),
            Some(own.as_str()),
            "the catalog plan is not offered twice"
        );
        assert!(hmo.candidates.iter().all(|c| c.name != "Humana Gold Plus (HMO-POS)" || c.plan_id.is_some()));

        let choices = [
            Choice {
                policies: vec![ann.clone(), bea.clone()],
                plan_id: None,
                cms: Some((2027, "H0001".into(), "001".into(), "000".into())),
            },
            Choice { policies: vec![pos.clone()], plan_id: Some(own.clone()), cms: None },
        ];
        let receipt = link(&mut db, &choices).unwrap();
        assert!(groups(&db).unwrap().is_empty());
        let policy = |id: &str| live(&db, "policy", id).unwrap();
        assert_eq!(policy(&ann)["plan_name"], "Humana Choice PPO (PPO)");
        assert_eq!(policy(&ann)["plan_year"], 2027);
        assert!(policy(&ann)["unmatched_reason"].is_null(), "sold in Ann's county");
        assert_eq!(policy(&bea)["unmatched_reason"], REASON, "Bea has no county to check");
        assert_eq!(policy(&pos)["commission"], 60000);
        let residual = rows(&db, "SELECT amount FROM policy_residual WHERE policy_id = ?1", [&pos]).unwrap();
        assert_eq!(residual[0]["amount"], 2500);
        assert_eq!(
            link(&mut db, &choices[1..]).unwrap_err(),
            AppError::Conflict,
            "a linked policy is refused"
        );

        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(groups(&db).unwrap().len(), 2);
        let added = rows(&db, "SELECT id FROM plan WHERE deleted_at IS NULL", []).unwrap();
        assert_eq!(added.len(), 1, "the plan added from CMS data goes with the undo");
    }

    #[test]
    fn a_policy_can_be_chosen_only_once_and_search_finds_any_plan() {
        let (mut db, [ann, ..]) = setup();
        let twice = Choice {
            policies: vec![ann.clone(), ann.clone()],
            plan_id: None,
            cms: Some((2027, "H0001".into(), "001".into(), "000".into())),
        };
        assert!(link(&mut db, &[twice]).is_err());
        let found = search(&db, Some(2027), "honor", std::slice::from_ref(&ann)).unwrap();
        assert_eq!((found[0].name.as_str(), found[0].sold_in), ("Humana Honor (PPO)", 1));
        assert!(search(&db, Some(2027), "h", &[]).unwrap().is_empty());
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
        link(&mut db, &[Choice { policies: vec![ann.clone()], plan_id: Some(plan), cms: None }]).unwrap();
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
        let (mut db, [ann, bea, _]) = setup();
        let set = row! { "stand_in_commission" => 50000 };
        crate::records::plan_types::save(&mut db, Some("pt-advantage".into()), set, None).unwrap();
        let plan = row! { "name" => "Humana Choice PPO (PPO)", "plan_type_id" => "pt-advantage", "carrier" => "Humana", "plan_year" => 2027 };
        let plan = plans::save(&mut db, None, plan, None, false).unwrap().id.unwrap();
        link(&mut db, &[Choice { policies: vec![ann.clone()], plan_id: Some(plan), cms: None }]).unwrap();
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
