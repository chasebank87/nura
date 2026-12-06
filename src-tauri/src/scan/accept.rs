//! Adds the approved records in one undoable step.

use rusqlite::{Connection, params};
use serde::Serialize;

use super::{
    Mode, fields, fill, forget,
    records::{self, Twins, problem},
    require,
};
use crate::{
    error::{Reason, Result, invalid},
    records::{Batch, Receipt, Row, customers, documents, live, policies},
    row,
    vault::{
        attempts::now,
        store::{Alive, Store},
    },
};

#[derive(Serialize, Debug, PartialEq, Clone, Default)]
pub struct Totals {
    pub pages: usize,
    pub read: usize,
    pub unread: usize,
    pub waiting: usize,
    pub found: usize,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub approved: usize,
    pub open: usize,
    /// People that the records are about, and those that can be added now.
    pub people: usize,
    pub people_approved: usize,
    pub policies_added: usize,
    pub policies_updated: usize,
    /// Lines that were skipped or added without a policy.
    pub policies_none: usize,
    pub lines: Lines,
}

/// Every printed line is one of these.
#[derive(Serialize, Debug, PartialEq, Clone, Default)]
pub struct Lines {
    pub printed: usize,
    /// In a record.
    pub records: usize,
    /// Titles, names of columns, page numbers and other text that is no record.
    pub left: usize,
    /// On a page whose records were not found yet.
    pub unclear: usize,
    /// Not read, and not decided.
    pub unread: usize,
    pub typed: usize,
    pub dismissed: usize,
}

pub fn totals(db: &Connection) -> Result<Totals> {
    records::follow_undo(db)?;
    let count = |table: &str, state: &str| -> Result<usize> {
        let sql = format!("SELECT count(*) FROM {table} WHERE ?1 = '' OR state = ?1");
        Ok(db.query_row(&sql, [state], |r| r.get::<_, i64>(0))? as usize)
    };
    let records = records::all(db)?;
    let leads = || records.iter().filter(|r| r.leads());
    let done = |kind: &str| -> Result<usize> {
        let sql = "SELECT count(*) FROM scan_record WHERE policy_done = ?1";
        Ok(db.query_row(sql, [kind], |r| r.get::<_, i64>(0))? as usize)
    };
    let line = |condition: &str| -> Result<usize> {
        let sql = format!("SELECT count(*) FROM scan_line WHERE {condition}");
        Ok(db.query_row(&sql, [], |r| r.get::<_, i64>(0))? as usize)
    };
    Ok(Totals {
        people: leads().count(),
        people_approved: leads().filter(|r| r.state == "approved").count(),
        policies_added: done("added")?,
        policies_updated: done("updated")?,
        policies_none: done("none")?,
        lines: Lines {
            printed: line("1")?,
            records: line("state = 'record'")?,
            left: line("state = 'left'")?,
            unclear: line("state = 'unclear'")?,
            unread: line("state = 'unread' AND decision IS NULL")?,
            typed: line("state = 'unread' AND decision = 'typed'")?,
            dismissed: line("state = 'unread' AND decision = 'dismissed'")?,
        },
        pages: count("scan_page", "")?,
        read: count("scan_page", "read")?,
        unread: count("scan_page", "unread")?,
        waiting: count("scan_page", "waiting")?,
        found: count("scan_record", "")?,
        added: count("scan_record", "added")?,
        updated: count("scan_record", "updated")?,
        skipped: count("scan_record", "skipped")?,
        approved: count("scan_record", "approved")?,
        open: count("scan_record", "open")?,
    })
}

#[derive(Serialize, Debug)]
pub struct Outcome {
    /// Nothing to undo when nothing was added.
    pub receipt: Option<Receipt>,
    pub totals: Totals,
    /// Records that changed meanwhile and need another look. Nothing was added then.
    pub reopened: usize,
    pub finished: bool,
    /// Nothing was left without a decision.
    pub complete: bool,
}

pub struct Choice {
    pub status: String,
    /// Keep the page pictures as documents. Only when finishing.
    pub keep: bool,
    /// Remove the scan afterwards. Records that are left then are not added.
    pub finish: bool,
}

/// Approved records that are no longer right, for example because a customer changed since.
fn reopen(db: &Connection) -> Result<usize> {
    let all = records::all(db)?;
    let twins = Twins::load(db, &all)?;
    let mut count = 0;
    for record in all.iter().filter(|r| r.leads()) {
        let lines = || all.iter().filter(|r| r.lead == record.id);
        if lines().all(|l| l.state != "approved") {
            continue;
        }
        // A line that came to this person later was not part of the approval.
        let whole = lines().all(|l| l.state == "approved");
        if !whole || problem(db, record, &twins.of(record), &all)?.is_some() {
            for line in lines().filter(|l| l.state == "approved") {
                db.execute("UPDATE scan_record SET state = 'open' WHERE id = ?1", [&line.id])?;
            }
            count += 1;
        }
    }
    Ok(count)
}

/// Pictures that become documents, taken before the database is locked for the change.
pub struct Kept {
    pub name: String,
    pub staged: crate::vault::store::Staged,
}

/// Reads every page picture back and stages it as a document. Protected numbers are painted over first.
pub fn keep(
    pages: Vec<(String, super::Picture, Vec<[f64; 4]>)>,
    from: &Store,
    to: &Store,
    alive: Alive,
) -> Result<Vec<Kept>> {
    pages
        .into_iter()
        .map(|(name, page, hidden)| {
            let mut image =
                zeroize::Zeroizing::new(from.read(&page.file, &page.wrapped, page.size, alive)?);
            if !hidden.is_empty() {
                image = super::vision::cover(&image, &hidden)?;
            }
            Ok(Kept { name, staged: to.stage_from(&image[..], alive)? })
        })
        .collect()
}

pub fn accept(db: &mut Connection, store: &Store, choice: &Choice, kept: &[Kept]) -> Result<Outcome> {
    require(db)?;
    super::not_fill(db)?;
    if !matches!(choice.status.as_str(), "lead" | "prospect" | "client" | "inactive") {
        return invalid("status", Reason::NotAllowed);
    }
    let reopened = reopen(db)?;
    if reopened > 0 {
        let totals = totals(db)?;
        return Ok(Outcome { receipt: None, totals, reopened, finished: false, complete: false });
    }
    let all = records::all(db)?;
    let approved: Vec<_> = all.iter().filter(|r| r.state == "approved").collect();
    let on = crate::records::today().to_string();
    let batch = Batch::begin(db, "Add scanned customers")?;
    for record in approved.iter().filter(|r| r.leads()) {
        let mut row = record.row();
        let (customer, done) = if record.action.as_deref() == Some("update") {
            let target = record.target.clone().ok_or(crate::error::AppError::NotFound)?;
            // The parts of the name come with it.
            let wanted = |field: &str| {
                record.fields.iter().any(|f| f == field || (f == "name" && field.ends_with("_name")))
            };
            let patch: Row = row.into_iter().filter(|(field, _)| wanted(field)).collect();
            // A policy that was already added to them in this step changed their version.
            let expected = record.target_version.filter(|_| !patch.is_empty());
            (customers::save_in(&batch, Some(target), patch, expected, None)?, "updated")
        } else {
            row.entry("status").or_insert_with(|| choice.status.clone().into());
            (customers::save_in(&batch, None, row, None, None)?, "added")
        };
        for line in approved.iter().filter(|r| r.lead == record.id) {
            let policy = line.has_policy().then(|| policy(&batch, &customer, line, &on)).transpose()?;
            batch.tx.execute(
                "UPDATE scan_record SET state = ?2, batch = ?3, policy_done = ?4 WHERE id = ?1",
                params![line.id, done, batch.id, policy],
            )?;
            seen(&batch, &line.fingerprint)?;
        }
    }
    if !approved.is_empty() {
        let pages: Vec<(String, Option<String>)> = batch
            .tx
            .prepare(
                "SELECT source_hash, text_hash FROM scan_page p WHERE EXISTS (SELECT 1 FROM scan_record r
                    WHERE r.batch = ?1 AND instr(r.cells, p.id) > 0)",
            )?
            .query_map([&batch.id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (source, text) in pages {
            seen(&batch, &source)?;
            if let Some(text) = text {
                seen(&batch, &text)?;
            }
        }
    }
    if choice.finish && choice.keep && !kept.is_empty() {
        let files = kept
            .iter()
            .map(|k| (&k.staged, row! { "name" => k.name, "category" => "scanned printout" }, true))
            .collect();
        documents::add_in(&batch, store, files, &[])?;
    }
    let found = totals(&batch.tx)?;
    if choice.finish {
        forget(&batch.tx)?;
    }
    let receipt = batch.commit(None)?;
    let any = !approved.is_empty() || (choice.finish && choice.keep && !kept.is_empty());
    let left = found.open + found.waiting + found.unread + found.lines.unread + found.lines.unclear;
    Ok(Outcome {
        receipt: any.then_some(receipt),
        totals: found,
        reopened: 0,
        finished: choice.finish,
        complete: left == 0,
    })
}

/// Writes every approved fill of a fill scan in one undoable step, one change per customer. `expected` is the
/// number of customers that the button showed.
pub fn fill(
    db: &mut Connection,
    store: &Store,
    choice: &Choice,
    kept: &[Kept],
    expected: usize,
) -> Result<Outcome> {
    super::only(db, Mode::Fill)?;
    let reopened = fill::reopen(db)?;
    if reopened > 0 {
        let totals = totals(db)?;
        return Ok(Outcome { receipt: None, totals, reopened, finished: false, complete: false });
    }
    let all = records::all(db)?;
    let approved: Vec<&records::Record> = all.iter().filter(|r| r.leads() && r.state == "approved").collect();
    let mut targets: Vec<&str> = approved.iter().filter_map(|r| r.target.as_deref()).collect();
    targets.sort_unstable();
    targets.dedup();
    if targets.len() != expected {
        return Err(crate::error::AppError::Conflict);
    }
    let batch = Batch::begin(db, "Fill in missing info")?;
    for target in &targets {
        let now = live(&batch.tx, "customer", target)?;
        let mut patch = Row::new();
        let mut version = None;
        for record in approved.iter().filter(|r| r.target.as_deref() == Some(*target)) {
            patch.extend(fill::patch(record, &now));
            version = record.target_version;
        }
        customers::save_in(&batch, Some((*target).to_owned()), patch, version, None)?;
    }
    // A second row of a customer that the review showed in the same entry, with nothing of its own to fill, is
    // done with the entry. Otherwise it would show as changed once its customer is filled.
    let merged = all.iter().filter(|r| {
        r.leads()
            && r.state == "open"
            && r.fields.is_empty()
            && r.target.as_deref().is_some_and(|t| targets.contains(&t))
            && approved.iter().any(|a| a.target == r.target && a.target_version == r.target_version)
    });
    for record in approved.iter().copied().chain(merged) {
        for line in all.iter().filter(|r| r.lead == record.id) {
            batch.tx.execute(
                "UPDATE scan_record SET state = 'updated', batch = ?2 WHERE id = ?1",
                params![line.id, batch.id],
            )?;
            seen(&batch, &line.fingerprint)?;
        }
    }
    if !approved.is_empty() {
        let pages: Vec<(String, Option<String>)> = batch
            .tx
            .prepare(
                "SELECT source_hash, text_hash FROM scan_page p WHERE EXISTS (SELECT 1 FROM scan_record r
                    WHERE r.batch = ?1 AND instr(r.cells, p.id) > 0)",
            )?
            .query_map([&batch.id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (source, text) in pages {
            seen(&batch, &source)?;
            if let Some(text) = text {
                seen(&batch, &text)?;
            }
        }
    }
    if choice.finish && choice.keep && !kept.is_empty() {
        let files = kept
            .iter()
            .map(|k| (&k.staged, row! { "name" => k.name, "category" => "scanned printout" }, true))
            .collect();
        documents::add_in(&batch, store, files, &[])?;
    }
    let found = totals(&batch.tx)?;
    let plan = fill::plan(&batch.tx)?;
    let left =
        plan.summary.questions + plan.summary.checks + plan.summary.changed + found.waiting + found.unread;
    if choice.finish {
        forget(&batch.tx)?;
    }
    let receipt = batch.commit(None)?;
    let any = !approved.is_empty() || (choice.finish && choice.keep && !kept.is_empty());
    Ok(Outcome {
        receipt: any.then_some(receipt),
        totals: found,
        reopened: 0,
        finished: choice.finish,
        complete: left == 0,
    })
}

/// Adds or changes the policy of one line, and says what it did.
fn policy(batch: &Batch, customer: &str, line: &records::Record, on: &str) -> Result<&'static str> {
    if !line.wants_policy() {
        return Ok("none");
    }
    let product = line.get("product").unwrap_or_default();
    let of = |p: &&fields::Product| p.name == product;
    let plan_type = line.extra.products.values().find(of).map(|p| p.plan_type.clone()).unwrap_or_default();
    let printed = policies::Printed {
        carrier: line.extra.carrier.clone(),
        plan_type: if plan_type.is_empty() { "Not set".into() } else { plan_type },
        product,
        number: line.get("policy_number"),
        sale: line.get("sale_date"),
        effective: line.get("effective_date"),
        end: line.get("end_date"),
        status: line.get("policy_status").unwrap_or_default(),
        allowance: line.get("allowance"),
        on: line.policy.iter().any(|r| r.field == "allowance").then(|| on.to_owned()),
    };
    if line.choice.action.as_deref() == Some("update") {
        let target = line.choice.target.clone().ok_or(crate::error::AppError::NotFound)?;
        policies::update_printed(batch, &target, &printed, &line.choice.fields, line.choice.version)?;
        return Ok("updated");
    }
    policies::create_printed(batch, customer, &printed)?;
    Ok("added")
}

/// Remembers a page or record by its checksum, to warn when it is scanned again.
fn seen(batch: &Batch, hash: &str) -> Result<()> {
    batch.tx.execute("INSERT OR IGNORE INTO scan_seen VALUES (?1, ?2)", params![hash, now() as i64])?;
    Ok(())
}
