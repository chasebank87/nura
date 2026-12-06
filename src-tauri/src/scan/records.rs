//! The records of a scan: finding them again without losing answers, and what the user decided.

use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    MAX_RECORDS, current,
    fields::{self, Edits, Extra, RECORD, Read},
    from_json, hash, json,
    layout::{self, Cell, Doubt, Group, Kind, Page, plain},
    not_fill, people, secret, sheet,
};
use crate::{
    error::{AppError, Reason, Result, invalid},
    records::{
        Row, csv, customers, live,
        merge::{Index, Likely},
    },
    vault::attempts::now,
};

/// Finds the records of every page that was read. Answers stay with a record that is still the same.
pub fn rebuild(db: &mut Connection) -> Result<()> {
    let Some(scan) = current(db)? else { return Ok(()) };
    let mut pages: Vec<Page> = vec![];
    {
        let mut query = db.prepare(
            "SELECT id, coalesce(words, '[]'), manual, coalesce(lines, '[]'), fits FROM scan_page
             WHERE state <> 'waiting' ORDER BY position",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let (words, manual): (String, Option<String>) = (row.get(1)?, row.get(2)?);
            let lines: String = row.get(3)?;
            pages.push(Page {
                id: row.get(0)?,
                words: from_json(&words)?,
                manual: manual.as_deref().map(from_json).transpose()?,
                lines: from_json(&lines)?,
                fits: row.get(4)?,
            });
        }
    }
    let mut found = layout::find(&pages);
    if found.records.len() > MAX_RECORDS {
        return invalid("records", Reason::TooLong);
    }
    let tx = db.transaction()?;
    for page in &mut pages {
        let which: Vec<usize> =
            found.secret.iter().filter(|(id, _)| *id == page.id).map(|(_, i)| *i).collect();
        if secret::hide(&mut page.words, &which) {
            tx.execute(
                "UPDATE scan_page SET words = ?2 WHERE id = ?1",
                params![page.id, json(&page.words)?],
            )?;
        }
        let columns = found.columns.iter().find(|c| c.page == page.id).map(json).transpose()?;
        tx.execute("UPDATE scan_page SET columns = ?2 WHERE id = ?1", params![page.id, columns])?;
    }
    save_lines(&tx, &pages, &mut found)?;
    save_groups(&tx, &scan, &found.groups)?;
    save_records(&tx, &scan, &found)?;
    tx.execute("DELETE FROM scan_group WHERE signature NOT IN (SELECT signature FROM scan_record)", [])?;
    // Text that looks like a protected number was hidden in the words already.
    tx.execute(
        "UPDATE scan SET left_out = ?1, unclear = ?2",
        params![json(&found.left_out)?, json(&found.unclear)?],
    )?;
    tx.commit()?;
    Ok(())
}

/// Says what became of every printed line. A line that the user wants to type becomes a record.
fn save_lines(tx: &Transaction, pages: &[Page], found: &mut layout::Structure) -> Result<()> {
    tx.execute(
        "DELETE FROM scan_line WHERE page_id NOT IN (SELECT id FROM scan_page WHERE state <> 'waiting')",
        [],
    )?;
    for page in pages {
        let spots: Vec<_> = found
            .records
            .iter()
            .flat_map(|r| &r.cells)
            .flat_map(|c| &c.spots)
            .filter(|s| s.page == page.id)
            .collect();
        let mut typed = vec![];
        for (at, line) in page.lines.iter().enumerate() {
            let read = page.words.iter().any(|w| w.line == Some(at));
            let state = if !read {
                "unread"
            } else if spots
                .iter()
                .any(|s| (line.at(s.x + s.w / 2.0) - (s.y + s.h / 2.0)).abs() < 0.9 * line.h.max(0.5 * s.h))
            {
                "record"
            } else if found.unclear.contains(&page.id) {
                "unclear"
            } else {
                "left"
            };
            let id = format!("{}:{at}", page.id);
            let [x, y, w, h] = line.spot();
            let spot = layout::Spot { page: page.id.clone(), x, y, w, h };
            tx.execute(
                "INSERT INTO scan_line (id, page_id, position, spot, state) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET spot = ?4, state = ?5",
                params![id, page.id, at as i64, json(&spot)?, state],
            )?;
            let decision: Option<String> =
                tx.query_row("SELECT decision FROM scan_line WHERE id = ?1", [&id], |r| r.get(0))?;
            if state == "unread" && decision.as_deref() == Some("typed") {
                typed.push((id, spot));
            }
        }
        drop(spots);
        for (id, spot) in typed {
            let group = match found.groups.iter().position(|g| g.kind == Kind::Sheet) {
                Some(at) => at,
                None if !found.groups.is_empty() => 0,
                None => {
                    found.groups.push(Group {
                        kind: Kind::Manual,
                        headings: vec!["Name".into()],
                        secret: vec![false],
                    });
                    0
                }
            };
            let mut cells = vec![Cell::default(); found.groups[group].headings.len()];
            cells[0] = Cell { sure: 1.0, unread: true, spots: vec![spot], ..Cell::default() };
            found.records.push(layout::Found { group, cells, doubts: vec![Doubt::Unread], key: Some(id) });
        }
    }
    // In the order of the pages and their lines, so people on lines below each other stay together.
    let place = |r: &layout::Found| {
        let spot = r.cells.iter().find_map(|c| c.spots.first());
        let page = spot.and_then(|s| pages.iter().position(|p| p.id == s.page)).unwrap_or(0);
        (page, spot.map_or(0.0, |s| s.y + s.h / 2.0))
    };
    if found.records.iter().any(|r| r.key.is_some()) {
        found.records.sort_by(|a, b| place(a).partial_cmp(&place(b)).unwrap_or(std::cmp::Ordering::Equal));
    }
    Ok(())
}

/// The columns in the order that a remembered matching has. Labels of a form can come in any order on paper.
fn stored_order(group: &Group) -> Vec<usize> {
    let mut order: Vec<usize> = (0..group.headings.len()).collect();
    if group.kind == Kind::Form {
        order.sort_by_key(|at| plain(&group.headings[*at]));
    }
    order
}

fn in_order(group: &Group, mapping: &[Option<String>]) -> Result<String> {
    let order = stored_order(group);
    json(&order.into_iter().map(|at| mapping.get(at).cloned().flatten()).collect::<Vec<_>>())
}

fn save_groups(tx: &Transaction, scan: &str, groups: &[Group]) -> Result<()> {
    for (position, group) in groups.iter().enumerate() {
        let signature = group.signature();
        let before: Option<(String, bool)> = tx
            .query_row(
                "SELECT mapping, confirmed, headings FROM scan_group WHERE signature = ?1",
                [&signature],
                |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, String>(2)?)),
            )
            .optional()?
            .map(|(mapping, confirmed, headings)| -> Result<(String, bool)> {
                let old = Group { headings: from_json(&headings)?, ..group.clone() };
                Ok((in_order(&old, &from_json::<Vec<Option<String>>>(&mapping)?)?, confirmed))
            })
            .transpose()?;
        let layout: Option<(String, String)> = tx
            .query_row("SELECT mapping, extra FROM scan_layout WHERE signature = ?1", [&signature], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let extra = layout.as_ref().map_or_else(|| "{}".to_owned(), |l| l.1.clone());
        let kept = layout.map(|l| l.0);
        let fits = |text: &str| -> Option<Vec<Option<String>>> {
            let stored: Vec<Option<String>> = from_json(text).ok()?;
            let order = stored_order(group);
            if stored.len() != order.len() {
                return None;
            }
            let mut mapping = vec![None; order.len()];
            for (field, at) in stored.into_iter().zip(order) {
                mapping[at] = field;
            }
            Some(mapping).filter(|m| fields::check_matching(group, m).is_ok())
        };
        let (mapping, remembered, confirmed) = match (&before, &kept) {
            (Some((text, confirmed)), _) if fits(text).is_some() => {
                (fits(text).unwrap_or_default(), kept.as_ref() == Some(text), *confirmed)
            }
            (_, Some(text)) if fits(text).is_some() => (fits(text).unwrap_or_default(), true, false),
            _ => (fields::guess(group), false, false),
        };
        tx.execute(
            "INSERT INTO scan_group (signature, scan_id, position, kind, headings, secret, mapping, remembered, confirmed, extra)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT (signature) DO UPDATE SET position = ?3,
                headings = ?5, secret = ?6, mapping = ?7, remembered = ?8, confirmed = ?9",
            params![
                signature,
                scan,
                position as i64,
                json(&group.kind)?,
                json(&group.headings)?,
                json(&group.secret)?,
                json(&mapping)?,
                remembered,
                confirmed,
                extra
            ],
        )?;
    }
    Ok(())
}

fn save_records(tx: &Transaction, scan: &str, found: &layout::Structure) -> Result<()> {
    let mut old: HashMap<String, (String, bool)> = HashMap::new();
    {
        let mut query = tx.prepare("SELECT key, id, state IN ('added', 'updated') FROM scan_record")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            old.insert(row.get(0)?, (row.get(1)?, row.get(2)?));
        }
    }
    let seen_pages: HashSet<String> = tx
        .prepare(&format!("SELECT id FROM scan_page p WHERE {SEEN}"))?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut times: HashMap<String, usize> = HashMap::new();
    for (position, record) in found.records.iter().enumerate() {
        let group = &found.groups[record.group];
        let text: Vec<String> = record.cells.iter().map(|c| plain(&c.text)).collect();
        let fingerprint = hash(text.join("|").as_bytes());
        let page =
            record.cells.iter().find_map(|c| c.spots.first()).map(|s| s.page.clone()).unwrap_or_default();
        let place = format!("{page}:{fingerprint}");
        let nth = times.entry(place.clone()).or_default();
        *nth += 1;
        let key = record.key.clone().unwrap_or_else(|| format!("{place}:{nth}"));
        let signature = group.signature();
        let (cells, doubts) = (json(&record.cells)?, json(&record.doubts)?);
        match old.remove(&key) {
            Some((id, _)) => {
                // An approval was for exactly these values. Spaces and signs are not in the key.
                let before: (String, String, String) = tx.query_row(
                    "SELECT signature, cells, doubts FROM scan_record WHERE id = ?1",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
                let old_cells: Vec<Cell> = from_json(&before.1)?;
                let same = before.0 == signature
                    && before.2 == doubts
                    && old_cells.len() == record.cells.len()
                    && old_cells.iter().zip(&record.cells).all(|(a, b)| {
                        (&a.text, a.hidden, a.crosses, a.sure, a.cut, a.unread)
                            == (&b.text, b.hidden, b.crosses, b.sure, b.cut, b.unread)
                            && a.alts == b.alts
                    });
                if !same {
                    tx.execute(
                        "UPDATE scan_record SET state = 'open', checked = '[]' WHERE id = ?1 AND state IN ('open', 'approved')",
                        [&id],
                    )?;
                }
                tx.execute(
                    "UPDATE scan_record SET signature = ?2, position = ?3, cells = ?4, doubts = ?5 WHERE id = ?1",
                    params![id, signature, position as i64, cells, doubts],
                )?;
            }
            None => {
                let before: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM scan_seen WHERE hash = ?1)",
                    [&fingerprint],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO scan_record (id, scan_id, signature, position, key, fingerprint, cells, doubts, seen)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        uuid::Uuid::new_v4().to_string(),
                        scan,
                        signature,
                        position as i64,
                        key,
                        fingerprint,
                        cells,
                        doubts,
                        before || seen_pages.contains(&page)
                    ],
                )?;
            }
        }
    }
    // What was added already still counts, whatever happens to its page.
    for (id, finished) in old.into_values() {
        if !finished {
            tx.execute("DELETE FROM scan_record WHERE id = ?1", [id])?;
        }
    }
    Ok(())
}

/// True for a page `p` that an earlier scan added records from.
pub const SEEN: &str =
    "EXISTS (SELECT 1 FROM scan_seen s WHERE s.hash = p.source_hash OR s.hash = p.text_hash)";

/// A word of a layout that the user gives a meaning once.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct WordView {
    pub text: String,
    pub count: usize,
    /// What it means, or what the app suggests.
    pub meaning: String,
    /// The plan type of a product.
    pub plan_type: String,
    pub confirmed: bool,
    pub cut: bool,
    /// Where it is printed first, to look at.
    pub spot: Option<layout::Spot>,
}

#[derive(Serialize, Clone, Debug)]
pub struct GroupView {
    pub signature: String,
    pub kind: Kind,
    pub headings: Vec<String>,
    /// Columns that can't be matched, because they hold protected numbers.
    pub secret: Vec<bool>,
    pub mapping: Vec<Option<String>>,
    pub remembered: bool,
    pub confirmed: bool,
    pub records: usize,
    /// The first values of each column, with protected numbers hidden.
    pub samples: Vec<Vec<String>>,
    pub extra: Extra,
    pub statuses: Vec<WordView>,
    pub products: Vec<WordView>,
}

/// What a status word probably means. The user confirms it.
fn suggest(text: &str, known: &Extra) -> String {
    let word = plain(text);
    // A cut-off word that starts like one that is known already.
    let same = known.statuses.iter().find(|(k, _)| {
        let k = plain(k);
        word.len() >= 5 && (k.starts_with(&word) || word.starts_with(&k))
    });
    if let Some((_, meaning)) = same {
        return meaning.clone();
    }
    let has = |all: &[&str]| all.iter().any(|w| word.starts_with(w));
    if has(&["active", "futureactive", "inforce", "enrolled", "approved", "futureac"]) {
        "active"
    } else if has(&["inactive", "term", "ended", "lapsed", "disenrolled", "expired", "deceased"]) {
        "ended"
    } else if has(&["applic", "pending", "submitted", "inprocess", "received", "quot"]) {
        "pending"
    } else if has(&["cancel", "withdrawn", "declined", "denied", "rejected", "void"]) {
        "cancelled"
    } else {
        ""
    }
    .into()
}

fn suggest_type(product: &str) -> &'static str {
    let word = plain(product);
    let has = |all: &[&str]| all.iter().any(|w| word.contains(w));
    if word.starts_with("pdp") {
        "Prescription Drug Plan"
    } else if has(&["hmo", "ppo", "pffs", "snp"]) {
        "Medicare Advantage"
    } else if has(&["medsup", "supplement", "medigap"]) {
        "Medicare Supplement"
    } else if word.starts_with("dental") {
        "Dental"
    } else if word.starts_with("vision") {
        "Vision"
    } else {
        ""
    }
}

/// True for a word with a speck or a piece of a letter in it.
fn odd(text: &str) -> bool {
    text.chars().any(|c| !(c.is_alphanumeric() || " -/&+()'".contains(c)))
        || text.starts_with(|c: char| !c.is_alphanumeric())
        || text.ends_with(['(', '-', '/', '&'])
}

/// The distinct words of one column, the most frequent first.
fn words(cells: &[Vec<Cell>], mapping: &[Option<String>], field: &str, extra: &Extra) -> Vec<WordView> {
    let Some(at) = mapping.iter().position(|m| m.as_deref() == Some(field)) else { return vec![] };
    let mut out: Vec<WordView> = vec![];
    for cell in cells.iter().filter_map(|c| c.get(at)) {
        let text = cell.text.trim();
        if text.is_empty() || cell.hidden || sheet::foreign(text) || sheet::placeholder(text) {
            continue;
        }
        match out.iter_mut().find(|w| w.text == text) {
            Some(word) => {
                word.count += 1;
                word.cut |= cell.cut;
            }
            None => {
                let (meaning, plan_type, confirmed) = if field == "product" {
                    match extra.products.get(text) {
                        Some(p) => (p.name.clone(), p.plan_type.clone(), true),
                        None => (text.to_owned(), suggest_type(text).to_owned(), false),
                    }
                } else {
                    match extra.statuses.get(text) {
                        Some(m) => (m.clone(), String::new(), true),
                        None => (suggest(text, extra), String::new(), false),
                    }
                };
                out.push(WordView {
                    text: text.to_owned(),
                    count: 1,
                    meaning,
                    plan_type,
                    confirmed,
                    cut: cell.cut,
                    spot: cell.spots.first().cloned(),
                });
            }
        }
    }
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.text.cmp(&b.text)));
    if field == "product" {
        let whole: Vec<String> =
            out.iter().filter(|w| !w.cut && !odd(&w.text)).map(|w| w.text.clone()).collect();
        for word in out.iter_mut().filter(|w| !w.confirmed && odd(&w.text)) {
            // A word with a speck beside it is the same word. One that is cut off is never completed.
            if let Some(name) = whole.iter().find(|w| plain(w) == plain(&word.text)) {
                word.meaning = name.clone();
                word.plan_type = suggest_type(name).into();
            }
        }
    }
    out
}

pub fn groups(db: &Connection) -> Result<Vec<GroupView>> {
    let mut query = db.prepare(
        "SELECT signature, kind, headings, secret, mapping, remembered, confirmed, extra FROM scan_group ORDER BY position",
    )?;
    let mut rows = query.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let text = |at: usize| -> Result<String> { Ok(r.get(at)?) };
        let mut group = GroupView {
            signature: text(0)?,
            kind: from_json(&text(1)?)?,
            headings: from_json(&text(2)?)?,
            secret: from_json(&text(3)?)?,
            mapping: from_json(&text(4)?)?,
            remembered: r.get(5)?,
            confirmed: r.get(6)?,
            records: 0,
            samples: vec![],
            extra: from_json(&text(7)?)?,
            statuses: vec![],
            products: vec![],
        };
        let cells: Vec<Vec<Cell>> = db
            .prepare_cached("SELECT cells FROM scan_record WHERE signature = ?1 ORDER BY position")?
            .query_map([&group.signature], |r| r.get::<_, String>(0))?
            .map(|c| from_json(&c?))
            .collect::<Result<_>>()?;
        group.records = cells.len();
        group.samples = vec![vec![]; group.headings.len()];
        for row in cells.iter().take(20) {
            for (list, cell) in group.samples.iter_mut().zip(row) {
                if list.len() < 3 && !cell.text.is_empty() {
                    list.push(cell.text.clone());
                }
            }
        }
        group.statuses = words(&cells, &group.mapping, "policy_status", &group.extra);
        group.products = words(&cells, &group.mapping, "product", &group.extra);
        out.push(group);
    }
    Ok(out)
}

/// Saves which column is which field, and remembers it for the next printout with these headings. `extra` holds
/// what the user said once for the whole layout.
pub fn matched(
    db: &mut Connection,
    signature: &str,
    mapping: &[Option<String>],
    extra: Option<&Extra>,
) -> Result<()> {
    let view = groups(db)?.into_iter().find(|g| g.signature == signature).ok_or(AppError::NotFound)?;
    let group = Group { kind: view.kind, headings: view.headings, secret: view.secret };
    fields::check_matching(&group, mapping)?;
    let extra = match extra {
        Some(extra) => checked_extra(extra)?,
        None => view.extra.clone(),
    };
    let text = json(mapping)?;
    let tx = db.transaction()?;
    let mapping_changed = tx.execute(
        "UPDATE scan_group SET mapping = ?2, confirmed = 1 WHERE signature = ?1 AND mapping <> ?2",
        params![signature, text],
    )?;
    if mapping_changed > 0 || extra != view.extra {
        // An approval was for other values.
        tx.execute(
            "UPDATE scan_record SET state = 'open', checked = '[]' WHERE signature = ?1 AND state IN ('open', 'approved')
             AND (?2 OR state = 'approved')",
            params![signature, mapping_changed > 0],
        )?;
    }
    tx.execute(
        "UPDATE scan_group SET confirmed = 1, extra = ?2 WHERE signature = ?1",
        params![signature, json(&extra)?],
    )?;
    let nameless = group.kind == Kind::Manual && group.headings.iter().all(|h| h.starts_with("Column "));
    // Columns without names say nothing about the next printout.
    if !nameless {
        // Words of earlier scans stay known.
        let mut all: Extra = tx
            .query_row("SELECT extra FROM scan_layout WHERE signature = ?1", [signature], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .map_or_else(|| Ok(Extra::default()), |t| from_json(&t))?;
        all.carrier = extra.carrier.clone();
        // A layout has a few words. Many different ones are a column of something else, such as names.
        const FEW: usize = 60;
        if extra.statuses.len() <= FEW {
            all.statuses.extend(extra.statuses.clone());
        }
        if extra.products.len() <= FEW {
            all.products.extend(extra.products.clone());
        }
        tx.execute(
            "INSERT INTO scan_layout (signature, mapping, used_at, extra) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (signature) DO UPDATE SET mapping = ?2, used_at = ?3, extra = ?4",
            params![signature, in_order(&group, mapping)?, now() as i64, json(&all)?],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn checked_extra(extra: &Extra) -> Result<Extra> {
    let mut out = extra.clone();
    out.carrier = out.carrier.trim().to_owned();
    if out.carrier.chars().count() > 200 {
        return invalid("carrier", Reason::TooLong);
    }
    out.statuses.retain(|_, m| !m.is_empty());
    if out.statuses.values().any(|m| !fields::MEANINGS.contains(&m.as_str())) {
        return invalid("statuses", Reason::NotAllowed);
    }
    for product in out.products.values_mut() {
        product.name = fields::check_edit("product", &product.name)?;
        product.plan_type = product.plan_type.trim().to_owned();
        if product.plan_type.chars().count() > 100 {
            return invalid("products", Reason::TooLong);
        }
    }
    out.products.retain(|_, p| !p.name.is_empty());
    let keys = out.statuses.keys().chain(out.products.keys());
    if keys.clone().count() > 2000 || keys.clone().any(|k| k.chars().count() > 300) {
        return invalid("statuses", Reason::TooLong);
    }
    if keys.clone().any(|k| secret::looks_secret(k) || secret::inside(k)) {
        return invalid("statuses", Reason::NotAllowed);
    }
    Ok(out)
}

/// What the user decided about the policy of a line.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct PolicyChoice {
    /// "add", "update" or "none". Without it the app adds, when no policy like it is here already.
    pub action: Option<String>,
    pub target: Option<String>,
    pub version: Option<i64>,
    pub fields: Vec<String>,
}

/// A policy that is here already and looks like the one on a line.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Existing {
    pub id: String,
    pub version: i64,
    pub customer_id: String,
    pub customer: String,
    pub plan_name: String,
    pub differences: Vec<Difference>,
}

/// One record as it is stored, with the matching of its group applied. A record is one printed line, or several
/// when they wrap. The first line of a person holds what is said about the person.
#[derive(Debug)]
pub struct Record {
    pub id: String,
    pub signature: String,
    pub confirmed: bool,
    pub fingerprint: String,
    pub cells: Vec<Cell>,
    pub doubts: Vec<Doubt>,
    pub seen: bool,
    pub edits: Edits,
    pub checked: BTreeSet<String>,
    pub state: String,
    pub action: Option<String>,
    pub target: Option<String>,
    pub target_version: Option<i64>,
    pub fields: Vec<String>,
    /// The customer. For a person on several lines it comes from all of them, and only the first line has it.
    pub reads: Vec<Read>,
    pub mapping: Vec<Option<String>>,
    pub extra: Extra,
    /// What the user said about which person this line is.
    pub person: Option<String>,
    /// The policy, when the layout has any.
    pub policy: Vec<Read>,
    pub choice: PolicyChoice,
    pub existing: Option<Existing>,
    /// An earlier line of this scan with the same policy.
    pub repeat: Option<String>,
    /// The first line of this person.
    pub lead: String,
    /// All lines of this person. Only the first line has them.
    pub lines: Vec<String>,
    /// People who may be the same one.
    pub offers: Vec<Near>,
    /// People with the same member ID and another name or birth date.
    pub apart: Vec<Near>,
    /// Customers who have a policy of these lines already.
    pub owners: Vec<Near>,
    /// Things about this person and all the lines that still need an answer, and policies that are added or changed.
    pub open: usize,
    pub policies: usize,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Near {
    pub id: String,
    pub name: String,
}

impl Record {
    pub fn row(&self) -> Row {
        fields::row(&self.reads)
    }

    pub fn leads(&self) -> bool {
        self.lead == self.id
    }

    pub fn has_policy(&self) -> bool {
        !self.policy.is_empty()
    }

    pub fn get(&self, field: &str) -> Option<String> {
        self.policy.iter().find(|r| r.field == field).and_then(|r| r.value.clone())
    }

    /// True when the line adds or changes a policy.
    pub fn wants_policy(&self) -> bool {
        self.has_policy()
            && self.choice.action.as_deref() != Some("none")
            && self.get("policy_status").as_deref() != Some("none")
    }

    /// Things about the policy of this line that still need an answer.
    pub fn open_policy(&self) -> usize {
        if !self.wants_policy() {
            return 0;
        }
        let unsaid = usize::from(self.extra.carrier.is_empty())
            + usize::from((self.existing.is_some() || self.repeat.is_some()) && self.choice.action.is_none());
        if self.choice.action.as_deref() == Some("update") {
            return unsaid;
        }
        self.policy.iter().filter(|r| r.open()).count() + unsaid
    }

    /// Things about this line itself, without its person.
    pub fn open_line(&self) -> usize {
        let about = (!self.doubts.is_empty() || self.seen) && !self.checked.contains(RECORD);
        self.open_policy() + usize::from(about)
    }

    /// Things about the person that still need an answer.
    pub fn open_person(&self) -> usize {
        self.reads.iter().filter(|r| r.open()).count() + self.offers.len() + self.apart.len()
    }

    pub fn finished(&self) -> bool {
        matches!(self.state.as_str(), "added" | "updated")
    }

    pub fn name(&self) -> String {
        let name = self.reads.iter().find(|r| r.field == "name");
        name.map(|r| r.value.clone().unwrap_or_else(|| r.read.clone())).unwrap_or_default()
    }

    pub fn spot(&self) -> Option<&layout::Spot> {
        self.cells.iter().find_map(|c| c.spots.first())
    }
}

/// Where the allowance of each line is printed, with a little room, to paint over on a kept page.
pub fn allowance_spots(db: &Connection) -> Result<Vec<layout::Spot>> {
    let mut out = vec![];
    for record in all(db)? {
        let Some(at) = record.mapping.iter().position(|m| m.as_deref() == Some("allowance")) else {
            continue;
        };
        for s in record.cells.get(at).map(|c| &c.spots[..]).unwrap_or_default() {
            let room = 0.4 * s.h;
            out.push(layout::Spot {
                x: s.x - room,
                y: s.y - room,
                w: s.w + 2.0 * room,
                h: s.h + 2.0 * room,
                ..s.clone()
            });
        }
    }
    Ok(out)
}

/// Puts records of an undone step back to approved. A fill takes the version its undo left, since that change
/// was the user's own and the fill can be applied again. That holds only while the customer still has what it
/// had before the fill: an edit made after the undo keeps the old version, so the fill waits for another look.
pub fn follow_undo(db: &Connection) -> Result<()> {
    let undone: Vec<(String, Option<String>, Option<String>, String)> = db
        .prepare_cached(
            "SELECT r.id, r.how, r.target, r.batch FROM scan_record r WHERE r.batch IS NOT NULL
             AND EXISTS (SELECT 1 FROM change c WHERE c.batch = r.batch AND c.undone = 1)",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, how, target, batch) in undone {
        let version = match (how, target) {
            (Some(_), Some(target)) => as_before_fill(db, &batch, &target)?,
            _ => None,
        };
        db.execute(
            "UPDATE scan_record SET state = 'approved', batch = NULL, policy_done = NULL,
                target_version = coalesce(?2, target_version) WHERE id = ?1",
            params![id, version],
        )?;
    }
    Ok(())
}

/// The customer's version now, when every value a fill can write is what it was before the fill of `batch`.
fn as_before_fill(db: &Connection, batch: &str, target: &str) -> Result<Option<i64>> {
    let before: Option<String> = db
        .query_row(
            "SELECT before FROM change WHERE batch = ?1 AND tbl = 'customer' AND row_id = ?2 ORDER BY id LIMIT 1",
            params![batch, target],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(before) = before else { return Ok(None) };
    let before: Row = from_json(&before)?;
    let now = match live(db, "customer", target) {
        Ok(now) => now,
        Err(AppError::NotFound) => return Ok(None),
        Err(other) => return Err(other),
    };
    let value = |row: &Row, field: &str| match row.get(field) {
        Some(v) if !super::fill::blank(v) => v.clone(),
        _ => Value::Null,
    };
    let fields = super::fill::FILLABLE.iter().chain(&["county_fips", "name", "first_name", "last_name"]);
    let same = fields.into_iter().all(|f| value(&before, f) == value(&now, f));
    Ok(if same { now["version"].as_i64() } else { None })
}

pub fn all(db: &Connection) -> Result<Vec<Record>> {
    let mut query = db.prepare_cached(
        "SELECT r.id, r.signature, coalesce(g.confirmed, 0), r.fingerprint, r.cells, r.doubts, r.seen, r.edits,
            r.checked, r.state, r.action, r.target, r.target_version, r.fields, coalesce(g.mapping, '[]'),
            coalesce(g.extra, '{}'), r.person, r.policy
         FROM scan_record r LEFT JOIN scan_group g ON g.signature = r.signature ORDER BY r.position, r.id",
    )?;
    let mut rows = query.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let text = |at: usize| -> Result<String> { Ok(r.get(at)?) };
        out.push(Record {
            lead: text(0)?,
            id: text(0)?,
            signature: text(1)?,
            confirmed: r.get(2)?,
            fingerprint: text(3)?,
            cells: from_json(&text(4)?)?,
            doubts: from_json(&text(5)?)?,
            seen: r.get(6)?,
            edits: from_json(&text(7)?)?,
            checked: from_json(&text(8)?)?,
            state: text(9)?,
            action: r.get(10)?,
            target: r.get(11)?,
            target_version: r.get(12)?,
            fields: from_json(&text(13)?)?,
            reads: vec![],
            mapping: from_json(&text(14)?)?,
            extra: from_json(&text(15)?)?,
            person: r.get(16)?,
            policy: vec![],
            choice: from_json(&text(17)?)?,
            existing: None,
            repeat: None,
            lines: vec![],
            offers: vec![],
            apart: vec![],
            owners: vec![],
            open: 0,
            policies: 0,
        });
    }
    people::assemble(db, &mut out)?;
    Ok(out)
}

pub fn one(db: &Connection, id: &str) -> Result<Record> {
    let mut records = all(db)?;
    let lead = lead_of(&records, id)?.id.clone();
    let at = records.iter().position(|r| r.id == lead).ok_or(AppError::NotFound)?;
    Ok(records.swap_remove(at))
}

/// The person that a line belongs to, as the first line of that person.
fn lead_of<'a>(records: &'a [Record], id: &str) -> Result<&'a Record> {
    let line = records.iter().find(|r| r.id == id).ok_or(AppError::NotFound)?;
    records.iter().find(|r| r.id == line.lead).ok_or(AppError::NotFound)
}

const IN_SCAN: &str = "record:";

/// Finds customers and other records of the scan that are likely the same person.
pub struct Twins {
    index: Index,
    prints: HashMap<String, Vec<(String, String)>>,
}

impl Twins {
    pub fn load(db: &Connection, records: &[Record]) -> Result<Self> {
        let mut index = Index::load(db)?;
        let mut prints: HashMap<String, Vec<(String, String)>> = HashMap::new();
        // A skipped record adds nobody, and an added one is a customer already.
        for record in records.iter().filter(|r| r.leads() && (r.state == "open" || r.state == "approved")) {
            index.add(&format!("{IN_SCAN}{}", record.id), &with_name(record));
            prints.entry(record.fingerprint.clone()).or_default().push((record.id.clone(), record.name()));
        }
        Ok(Self { index, prints })
    }

    pub fn of(&self, record: &Record) -> Vec<Likely> {
        let me = format!("{IN_SCAN}{}", record.id);
        let mut out = self.index.find(&record.row(), Some(&me));
        if record.has_policy() {
            // Couples share a phone and an email. Lines of one person are offered to be put together instead.
            out.retain(|l| !l.id.starts_with(IN_SCAN));
            for owner in &record.owners {
                if out.iter().all(|l| l.id != owner.id) {
                    out.push(Likely { id: owner.id.clone(), name: owner.name.clone(), why: vec![] });
                }
            }
            return out;
        }
        for (id, name) in self.prints.get(&record.fingerprint).into_iter().flatten() {
            let id = format!("{IN_SCAN}{id}");
            if id != me && out.iter().all(|l| l.id != id) {
                // Every word of the two is the same, which no single field has to show.
                out.push(Likely { id, name: name.clone(), why: vec![] });
            }
        }
        out
    }
}

fn with_name(record: &Record) -> Row {
    let mut row = record.row();
    row.entry("name").or_insert_with(|| record.name().into());
    row
}

#[derive(Serialize, Debug)]
pub struct Summary {
    pub id: String,
    pub name: String,
    pub state: String,
    pub signature: String,
    /// The page where it starts.
    pub page: String,
    /// Things that still need an answer.
    pub open: usize,
    pub twins: usize,
    /// It can be approved with the other clear ones.
    pub clear: bool,
    /// Printed lines, and policies that they add or change.
    pub lines: usize,
    pub policies: usize,
}

fn clear(record: &Record, twins: &[Likely]) -> bool {
    record.leads() && record.state == "open" && record.confirmed && record.open == 0 && twins.is_empty()
}

/// One entry for each person.
pub fn summaries(db: &Connection) -> Result<Vec<Summary>> {
    follow_undo(db)?;
    let records = all(db)?;
    let twins = Twins::load(db, &records)?;
    Ok(records
        .iter()
        .filter(|r| r.leads())
        .map(|r| {
            let found = if r.finished() { vec![] } else { twins.of(r) };
            Summary {
                id: r.id.clone(),
                name: r.name(),
                state: r.state.clone(),
                signature: r.signature.clone(),
                page: r.spot().map(|s| s.page.clone()).unwrap_or_default(),
                open: r.open,
                clear: clear(r, &found),
                twins: found.len(),
                lines: r.lines.len(),
                policies: r.policies,
            }
        })
        .collect())
}

/// One printed line of a person, with its policy.
#[derive(Serialize, Debug)]
pub struct LineView {
    pub id: String,
    pub reads: Vec<Read>,
    pub doubts: Vec<Doubt>,
    pub seen: bool,
    pub checked: bool,
    pub open: usize,
    pub choice: PolicyChoice,
    pub existing: Option<Existing>,
    /// The name of an earlier line with the same policy.
    pub repeat: Option<String>,
    pub wants: bool,
    /// Where it is printed.
    pub spots: Vec<layout::Spot>,
}

#[derive(Serialize, Debug)]
pub struct Detail {
    pub id: String,
    pub state: String,
    pub reads: Vec<Read>,
    pub doubts: Vec<Doubt>,
    pub seen: bool,
    /// The user said that the record itself is right.
    pub checked: bool,
    pub likely: Vec<Likely>,
    pub action: Option<String>,
    pub target: Option<String>,
    pub fields: Vec<String>,
    pub cells: Vec<Cell>,
    pub carrier: String,
    pub lines: Vec<LineView>,
    pub offers: Vec<Near>,
    pub apart: Vec<Near>,
}

pub fn detail(db: &Connection, id: &str) -> Result<Detail> {
    let records = all(db)?;
    let twins = Twins::load(db, &records)?;
    let record = lead_of(&records, id)?;
    let lines = records.iter().filter(|r| r.lead == record.id && r.has_policy());
    Ok(Detail {
        likely: if record.finished() { vec![] } else { twins.of(record) },
        checked: record.checked.contains(RECORD),
        id: record.id.clone(),
        state: record.state.clone(),
        reads: record.reads.clone(),
        doubts: record.doubts.clone(),
        seen: record.seen,
        action: record.action.clone(),
        target: record.target.clone(),
        fields: record.fields.clone(),
        cells: records.iter().filter(|r| r.lead == record.id).flat_map(|r| r.cells.clone()).collect(),
        carrier: record.extra.carrier.clone(),
        lines: lines
            .map(|r| LineView {
                id: r.id.clone(),
                reads: r.policy.clone(),
                doubts: r.doubts.clone(),
                seen: r.seen,
                checked: r.checked.contains(RECORD),
                open: r.open_line(),
                choice: r.choice.clone(),
                existing: r.existing.clone(),
                repeat: r.repeat.as_ref().and_then(|id| lead_of(&records, id).ok()).map(Record::name),
                wants: r.wants_policy(),
                spots: r.cells.iter().flat_map(|c| c.spots.clone()).collect(),
            })
            .collect(),
        offers: record.offers.clone(),
        apart: record.apart.clone(),
    })
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Difference {
    pub field: &'static str,
    pub now: Option<String>,
    pub new: String,
}

/// Values of a record that differ from a customer. An empty value never replaces one.
pub fn differences(db: &Connection, record: &Record, customer: &str) -> Result<Vec<Difference>> {
    let now = live(db, "customer", customer)?;
    let row = record.row();
    let text = |row: &Row, f: &str| row.get(f).and_then(Value::as_str).map(str::to_owned);
    Ok(csv::FIELDS
        .iter()
        .filter_map(|field| {
            let new = text(&row, field)?;
            let now = text(&now, field);
            (now.as_ref() != Some(&new)).then_some(Difference { field, now, new })
        })
        .collect())
}

/// A changed record has to be approved again, with all lines of its person. New values can match other people, so
/// that is chosen again too.
fn save_answers(db: &Connection, records: &[Record], record: &Record, changed: bool) -> Result<()> {
    db.execute(
        "UPDATE scan_record SET edits = ?2, checked = ?3 WHERE id = ?1",
        params![record.id, json(&record.edits)?, json(&record.checked)?],
    )?;
    reopen(db, records, &record.lead)?;
    if changed {
        db.execute(
            "UPDATE scan_record SET action = NULL, target = NULL, fields = '[]' WHERE id = ?1",
            [&record.lead],
        )?;
    }
    Ok(())
}

fn reopen(db: &Connection, records: &[Record], lead: &str) -> Result<()> {
    for line in records.iter().filter(|r| r.lead == lead && !r.finished()) {
        db.execute("UPDATE scan_record SET state = 'open' WHERE id = ?1", [&line.id])?;
    }
    Ok(())
}

fn editable(records: &[Record], id: &str) -> Result<usize> {
    let at = records.iter().position(|r| r.id == id).ok_or(AppError::NotFound)?;
    if records[at].finished() { Err(AppError::Conflict) } else { Ok(at) }
}

/// What is said about a person is kept with the first line. What is said about a policy stays with its line.
fn home(records: &[Record], id: &str, field: &str) -> Result<usize> {
    let at = editable(records, id)?;
    if fields::POLICY.contains(&field) || field == RECORD {
        return Ok(at);
    }
    let lead = records[at].lead.clone();
    editable(records, &lead)
}

/// Keeps what the user typed. No value goes back to what was read.
pub fn edit(db: &Connection, id: &str, field: &str, value: Option<&str>) -> Result<()> {
    let mut records = all(db)?;
    let at = home(&records, id, field)?;
    let record = &mut records[at];
    // A part of the name is an answer about the name.
    let part = field.ends_with("_name");
    record.checked.remove(if part { "name" } else { field });
    match value {
        Some(value) => drop(record.edits.insert(field.to_owned(), fields::check_edit(field, value)?)),
        None => drop(record.edits.remove(field)),
    }
    // A whole name, or going back to what was read, takes the place of typed parts.
    if field == "name" {
        record.edits.retain(|f, _| !f.ends_with("_name"));
    }
    let policy = fields::POLICY.contains(&field);
    save_answers(db, &records, &records[at], !policy)
}

/// The user looked at a marked value, or at the record itself, and says that it is right as it is. "offer:" and
/// "apart:" with the ID of another person say that it is someone else.
pub fn settle(db: &Connection, id: &str, field: &str, right: bool) -> Result<()> {
    let mut records = all(db)?;
    let person = field.starts_with("offer:") || field.starts_with("apart:");
    if !person && field != RECORD && !csv::FIELDS.contains(&field) && !fields::POLICY.contains(&field)
        || field.len() > 60
    {
        return invalid("field", Reason::NotAllowed);
    }
    let at = home(&records, id, field)?;
    let record = &mut records[at];
    if right {
        record.checked.insert(field.to_owned());
    } else {
        record.checked.remove(field);
    }
    save_answers(db, &records, &records[at], false)
}

/// Puts a line, with the rest of its person, to another person, or takes one line out of its person.
pub fn join(db: &Connection, id: &str, with: Option<&str>) -> Result<()> {
    let records = all(db)?;
    let at = editable(&records, id)?;
    let person = match with {
        Some(other) => {
            let other = &records[editable(&records, other)?];
            if other.lead == records[at].lead || !other.has_policy() || !records[at].has_policy() {
                return invalid("person", Reason::NotAllowed);
            }
            reopen(db, &records, &other.lead)?;
            format!("={}", other.lead)
        }
        None => people::ALONE.to_owned(),
    };
    let lead = records[at].lead.clone();
    reopen(db, &records, &lead)?;
    let joined: Vec<&Record> =
        records.iter().filter(|r| r.id == id || with.is_some() && r.id == lead).collect();
    for line in joined {
        // What was said about the person is asked again, because more lines say something now.
        let mut checked = line.checked.clone();
        checked.retain(|c| !csv::FIELDS.contains(&c.as_str()));
        db.execute(
            "UPDATE scan_record SET person = ?2, checked = ?3, action = NULL, target = NULL, fields = '[]' WHERE id = ?1",
            params![line.id, person, json(&checked)?],
        )?;
    }
    db.execute("UPDATE scan_record SET action = NULL, target = NULL, fields = '[]' WHERE id = ?1", [&lead])?;
    Ok(())
}

/// What happens with the policy of one line.
pub fn choose_policy(db: &Connection, id: &str, action: Option<&str>, wanted: &[String]) -> Result<()> {
    let records = all(db)?;
    let record = &records[editable(&records, id)?];
    let mut choice = PolicyChoice { action: action.map(str::to_owned), ..PolicyChoice::default() };
    match action {
        None | Some("add" | "none") => {}
        Some("update") => {
            let Some(existing) = &record.existing else { return invalid("policy", Reason::NotAllowed) };
            if wanted.is_empty() || !wanted.iter().all(|f| existing.differences.iter().any(|d| d.field == f))
            {
                return invalid("fields", Reason::Required);
            }
            choice.target = Some(existing.id.clone());
            choice.version = Some(existing.version);
            choice.fields = wanted.to_vec();
        }
        Some(_) => return invalid("action", Reason::NotAllowed),
    }
    db.execute("UPDATE scan_record SET policy = ?2 WHERE id = ?1", params![id, json(&choice)?])?;
    reopen(db, &records, &record.lead)
}

/// Why an approved record can't be added as it is.
pub fn problem(
    db: &Connection,
    record: &Record,
    twins: &[Likely],
    records: &[Record],
) -> Result<Option<AppError>> {
    let no = |field, reason| Ok(Some(AppError::Invalid { field, reason }));
    if !record.confirmed {
        return no("mapping", Reason::Required);
    }
    let lines = || records.iter().filter(|r| r.lead == record.id);
    if lines().any(|l| l.wants_policy() && l.extra.carrier.is_empty()) {
        return no("carrier", Reason::Required);
    }
    if record.open > 0 {
        return no("record", Reason::Required);
    }
    for line in lines().filter(|l| l.choice.action.as_deref() == Some("update")) {
        let Some(existing) = &line.existing else { return no("policy", Reason::NotAllowed) };
        if Some(&existing.id) != line.choice.target.as_ref() || Some(existing.version) != line.choice.version
        {
            return Ok(Some(AppError::Conflict));
        }
        // The policy of one customer says nothing about another.
        if record.action.as_deref() != Some("update") || record.target.as_ref() != Some(&existing.customer_id)
        {
            return no("policy_owner", Reason::NotAllowed);
        }
        let twice = records.iter().any(|r| {
            r.id != line.id
                && r.choice.action.as_deref() == Some("update")
                && r.choice.target == line.choice.target
                && (r.lead == record.id || r.state == "approved")
        });
        if twice {
            return no("policy", Reason::NotAllowed);
        }
    }
    if let Err(error) = customers::check_new(&mut record.row()) {
        return Ok(Some(error));
    }
    if record.action.is_none() && !twins.is_empty() {
        return no("action", Reason::Required);
    }
    if record.action.as_deref() != Some("update") {
        return Ok(None);
    }
    let Some(target) = &record.target else { return no("target", Reason::Required) };
    let now = match live(db, "customer", target) {
        Ok(now) => now,
        Err(AppError::NotFound) => return no("target", Reason::NotAllowed),
        Err(other) => return Err(other),
    };
    if now["version"].as_i64() != record.target_version {
        return Ok(Some(AppError::Conflict));
    }
    let differ = differences(db, record, target)?;
    // Lines can bring policies to a customer whose own values stay as they are.
    let only_policies = lines().any(Record::wants_policy) && record.fields.is_empty();
    if !only_policies
        && (record.fields.is_empty() || !record.fields.iter().all(|f| differ.iter().any(|d| d.field == f)))
    {
        return no("fields", Reason::Required);
    }
    // Two records must not write over each other.
    let twice = records.iter().any(|r| {
        r.id != record.id && r.leads() && r.state == "approved" && r.target.as_ref() == Some(target)
    });
    if twice { no("target", Reason::NotAllowed) } else { Ok(None) }
}

#[derive(Deserialize, Debug, Default)]
pub struct Decision {
    pub state: String,
    pub action: Option<String>,
    pub target: Option<String>,
    #[serde(default)]
    pub fields: Vec<String>,
}

pub fn decide(db: &Connection, id: &str, decision: Decision) -> Result<()> {
    not_fill(db)?;
    let mut records = all(db)?;
    let lead = lead_of(&records, id)?.id.clone();
    let at = records.iter().position(|r| r.id == lead).ok_or(AppError::NotFound)?;
    if records.iter().any(|r| r.lead == lead && r.finished()) {
        return Err(AppError::Conflict);
    }
    if !matches!(decision.state.as_str(), "open" | "approved" | "skipped") {
        return invalid("state", Reason::NotAllowed);
    }
    if !decision.action.as_deref().is_none_or(|a| matches!(a, "add" | "update")) {
        return invalid("action", Reason::NotAllowed);
    }
    let update = decision.action.as_deref() == Some("update");
    let record = &mut records[at];
    record.state = decision.state;
    record.action = decision.action;
    record.target = decision.target.filter(|_| update);
    record.fields = if update { decision.fields } else { vec![] };
    record.target_version = match &record.target {
        Some(target) => live(db, "customer", target)?["version"].as_i64(),
        None => None,
    };
    let record = &records[at];
    if record.state == "approved" {
        let twins = Twins::load(db, &records)?;
        if let Some(error) = problem(db, record, &twins.of(record), &records)? {
            return Err(error);
        }
    }
    db.execute(
        "UPDATE scan_record SET action = ?2, target = ?3, target_version = ?4, fields = ?5 WHERE id = ?1",
        params![lead, record.action, record.target, record.target_version, json(&record.fields)?],
    )?;
    set_state(db, &records, &lead, &record.state)
}

/// All lines of a person are decided together, so no line is left over.
pub fn set_state(db: &Connection, records: &[Record], lead: &str, state: &str) -> Result<()> {
    for line in records.iter().filter(|r| r.lead == lead) {
        db.execute("UPDATE scan_record SET state = ?2 WHERE id = ?1", params![line.id, state])?;
    }
    Ok(())
}

/// Approves every record without a mark. `expected` is the count that the user saw.
pub fn approve_clear(db: &mut Connection, expected: usize) -> Result<()> {
    not_fill(db)?;
    let records = all(db)?;
    let twins = Twins::load(db, &records)?;
    let ids: Vec<&str> = records.iter().filter(|r| clear(r, &twins.of(r))).map(|r| r.id.as_str()).collect();
    if ids.len() != expected {
        return Err(AppError::Conflict);
    }
    let tx = db.transaction()?;
    for id in ids {
        set_state(&tx, &records, id, "approved")?;
    }
    tx.commit()?;
    Ok(())
}

/// A printed line that the reader saw nothing on.
#[derive(Serialize, Debug)]
pub struct UnreadLine {
    pub id: String,
    pub spot: layout::Spot,
    pub decision: Option<String>,
}

pub fn unread(db: &Connection) -> Result<Vec<UnreadLine>> {
    let mut query = db.prepare(
        "SELECT l.id, l.spot, l.decision FROM scan_line l JOIN scan_page p ON p.id = l.page_id
         WHERE l.state = 'unread' ORDER BY p.position, l.position",
    )?;
    let mut rows = query.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let spot: String = r.get(1)?;
        out.push(UnreadLine { id: r.get(0)?, spot: from_json(&spot)?, decision: r.get(2)? });
    }
    Ok(out)
}

/// Nothing to add on this line, or a record that the user types. Without a decision it is open again.
pub fn decide_line(db: &mut Connection, id: &str, decision: Option<&str>) -> Result<()> {
    if !decision.is_none_or(|d| matches!(d, "dismissed" | "typed")) {
        return invalid("decision", Reason::NotAllowed);
    }
    let added: bool = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM scan_record WHERE key = ?1 AND state IN ('added', 'updated'))",
        [id],
        |r| r.get(0),
    )?;
    if added {
        return Err(AppError::Conflict);
    }
    let changed = db.execute(
        "UPDATE scan_line SET decision = ?2 WHERE id = ?1 AND state = 'unread'",
        params![id, decision],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound);
    }
    rebuild(db)
}

/// The user said that the columns found on these pages are right.
pub fn columns_fit(db: &mut Connection, pages: &[String]) -> Result<()> {
    for page in pages {
        db.execute("UPDATE scan_page SET fits = 1 WHERE id = ?1", [page])?;
    }
    rebuild(db)
}
