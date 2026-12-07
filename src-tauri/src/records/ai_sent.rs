//! The rows of "What Nura sent" (`ai_egress`) and this device's monthly spend (`ai_usage`). Both tables
//! stay on this device. `src/ai/` holds no SQL, so `ai::sent` and `ai::budget` keep their rows through
//! these functions.
//!
//! Each row is one HTTP attempt. A row that may still be billed holds a reserve: the worst case the call
//! could cost. It counts toward the month's spend until the reply says what the call cost. A row whose
//! delivery Nura can't know keeps its reserve for good.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;

use crate::error::{AppError, Result};

/// The columns `ai_egress` gets from this ticket. `ai_egress` and `ai_usage` came empty from the assistant
/// tables. It only adds columns, and only once, as each entry in `MIGRATIONS` runs once.
pub const MIGRATION: &str = "
ALTER TABLE ai_egress ADD COLUMN destination TEXT NOT NULL DEFAULT 'openrouter';
ALTER TABLE ai_egress ADD COLUMN path TEXT NOT NULL DEFAULT '';
ALTER TABLE ai_egress ADD COLUMN body TEXT;
ALTER TABLE ai_egress ADD COLUMN routing TEXT;
ALTER TABLE ai_egress ADD COLUMN requested_model TEXT;
ALTER TABLE ai_egress ADD COLUMN served_model TEXT;
ALTER TABLE ai_egress ADD COLUMN provider TEXT;
ALTER TABLE ai_egress ADD COLUMN generation TEXT;
ALTER TABLE ai_egress ADD COLUMN status TEXT NOT NULL DEFAULT 'prepared' CHECK (status IN (
    'prepared', 'blocked', 'sent', 'response_received', 'response_discarded', 'delivery_unknown',
    'failed_before_send'));
ALTER TABLE ai_egress ADD COLUMN code TEXT;
ALTER TABLE ai_egress ADD COLUMN tools TEXT NOT NULL DEFAULT '[]';
ALTER TABLE ai_egress ADD COLUMN suppressed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE ai_egress ADD COLUMN redactions TEXT NOT NULL DEFAULT '{}';
ALTER TABLE ai_egress ADD COLUMN month TEXT NOT NULL DEFAULT '';
ALTER TABLE ai_egress ADD COLUMN reserve REAL NOT NULL DEFAULT 0;
ALTER TABLE ai_egress ADD COLUMN cost REAL;
ALTER TABLE ai_egress ADD COLUMN retry INTEGER NOT NULL DEFAULT 0;
ALTER TABLE ai_egress ADD COLUMN conversation_id TEXT;
ALTER TABLE ai_egress ADD COLUMN turn TEXT;
CREATE INDEX IF NOT EXISTS ai_egress_month ON ai_egress (device_id, month);
CREATE INDEX IF NOT EXISTS ai_egress_turn ON ai_egress (turn);";

/// The statuses whose reserve still counts while the row has no cost: the call may have been billed. A
/// reply that reached Nura without `usage.cost` keeps its reserve too.
const HOLDING: &str = "('prepared', 'sent', 'response_received', 'delivery_unknown', 'response_discarded')";

/// This device's id, as `ai_egress` and `ai_usage` carry it.
pub fn device(db: &Connection) -> Result<String> {
    Ok(format!("{:016x}", crate::sync::device_id(db)?))
}

/// A new row. `body` is `None` for a blocked request, which never had bytes to keep.
pub struct New<'a> {
    pub at: i64,
    pub month: &'a str,
    pub destination: &'a str,
    pub path: &'a str,
    pub body: Option<&'a str>,
    pub routing: Option<&'a str>,
    pub requested_model: Option<&'a str>,
    pub status: &'a str,
    pub code: Option<&'a str>,
    pub suppressed: u32,
    pub redactions: &'a str,
    pub reserve: f64,
    pub retry: bool,
    pub conversation: Option<&'a str>,
    pub turn: Option<&'a str>,
}

fn insert(db: &Connection, device: &str, row: &New) -> Result<i64> {
    db.prepare_cached(
        "INSERT INTO ai_egress (device_id, at, month, destination, path, body, routing, requested_model, status,
             code, suppressed, redactions, reserve, retry, conversation_id, turn)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?
    .execute(params![
        device,
        row.at,
        row.month,
        row.destination,
        row.path,
        row.body,
        row.routing,
        row.requested_model,
        row.status,
        row.code,
        row.suppressed,
        row.redactions,
        row.reserve,
        row.retry,
        row.conversation,
        row.turn,
    ])?;
    Ok(db.last_insert_rowid())
}

/// Writes a row that holds no reserve, such as a blocked request.
pub fn record(db: &Connection, row: &New) -> Result<i64> {
    insert(db, &device(db)?, row)
}

/// This device's spend in one month.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Spend {
    /// What replies said their calls cost, in US dollars.
    pub settled: f64,
    /// Reserves of calls that may have been billed and whose cost isn't known.
    pub held: f64,
    /// Replies that reported a cost.
    pub requests: u64,
}

impl Spend {
    pub fn total(&self) -> f64 {
        self.settled + self.held
    }
}

fn spend_of(db: &Connection, device: &str, month: &str) -> Result<Spend> {
    let (settled, requests) = db
        .prepare_cached("SELECT cost, requests FROM ai_usage WHERE month = ?1 AND device_id = ?2")?
        .query_row([month, device], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, i64>(1)?)))
        .optional()?
        .unwrap_or((0.0, 0));
    let held: f64 = db
        .prepare_cached(&format!(
            "SELECT coalesce(sum(reserve), 0) FROM ai_egress
             WHERE device_id = ?1 AND month = ?2 AND cost IS NULL AND status IN {HOLDING}"
        ))?
        .query_row([device, month], |r| r.get(0))?;
    Ok(Spend { settled, held, requests: requests.max(0) as u64 })
}

/// This device's spend in `month`. Rows another device wrote, such as ones a restored backup brought,
/// don't count.
pub fn spend(db: &Connection, month: &str) -> Result<Spend> {
    spend_of(db, &device(db)?, month)
}

/// Dollars as whole millionths, so that sums compare exactly.
pub fn micros(dollars: f64) -> i64 {
    (dollars * 1_000_000.0).round() as i64
}

/// Writes a `prepared` row with its reserve, if the month's spend plus the reserve stays within `cap`.
/// The check and the write are one transaction that takes the write lock first, so two calls can't both
/// pass on the same spend. `Ok(Err(spend))` is a refusal, with the spend that caused it.
pub fn reserve(db: &mut Connection, row: &New, cap: f64) -> Result<std::result::Result<i64, Spend>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let device = device(&tx)?;
    let spend = spend_of(&tx, &device, row.month)?;
    if micros(spend.total()) + micros(row.reserve) > micros(cap) {
        return Ok(Err(spend));
    }
    let id = insert(&tx, &device, row)?;
    tx.commit()?;
    Ok(Ok(id))
}

/// Moves a `prepared` row to `sent`, just before its bytes go to Swift. Fails if the row is gone or moved.
pub fn mark_sent(db: &Connection, id: i64) -> Result<()> {
    let changed = db
        .prepare_cached("UPDATE ai_egress SET status = 'sent' WHERE id = ?1 AND status = 'prepared'")?
        .execute([id])?;
    if changed == 1 { Ok(()) } else { Err(AppError::Storage) }
}

/// How an attempt ended.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settle {
    pub status: &'static str,
    pub code: Option<&'static str>,
    pub served_model: Option<String>,
    pub provider: Option<String>,
    pub generation: Option<String>,
    /// The tools the reply called, as a JSON array.
    pub tools: String,
    /// What the reply said the call cost. `None` keeps the reserve, unless the status releases it.
    pub cost: Option<f64>,
}

/// Records how an attempt ended, and adds a reported cost to this device's month. One transaction.
pub fn settle(db: &mut Connection, id: i64, end: &Settle) -> Result<()> {
    let tx = db.transaction()?;
    let found: Option<(String, String)> = tx
        .prepare_cached("SELECT device_id, month FROM ai_egress WHERE id = ?1 AND cost IS NULL")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    // A row already settled, or deleted with "Delete all", stays as it is.
    let Some((device, month)) = found else { return Ok(()) };
    tx.prepare_cached(
        "UPDATE ai_egress SET status = ?2, code = ?3, served_model = ?4, provider = ?5, generation = ?6,
             tools = ?7, cost = ?8
         WHERE id = ?1",
    )?
    .execute(params![
        id,
        end.status,
        end.code,
        end.served_model,
        end.provider,
        end.generation,
        if end.tools.is_empty() { "[]" } else { &end.tools },
        end.cost,
    ])?;
    if let Some(cost) = end.cost {
        tx.prepare_cached(
            "INSERT INTO ai_usage (month, device_id, cost, requests) VALUES (?1, ?2, ?3, 1)
             ON CONFLICT (month, device_id) DO UPDATE SET cost = cost + excluded.cost, requests = requests + 1",
        )?
        .execute(params![month, device, cost])?;
    }
    tx.commit()?;
    Ok(())
}

/// Rows left `prepared` or `sent` from before `before`, by a run that ended without settling them (the app
/// quit or crashed). Nura can't tell whether they reached OpenRouter, so they keep their reserve. A result
/// handed to an MCP client is `sent` once it is written, and stays so.
pub fn unknown_since(db: &Connection, before: i64) -> Result<usize> {
    Ok(db
        .prepare_cached(
            "UPDATE ai_egress SET status = 'delivery_unknown'
             WHERE status IN ('prepared', 'sent') AND at < ?1 AND destination = 'openrouter'",
        )?
        .execute([before])?)
}

/// How many rows of one conversation went to one of `paths`, whatever their status. The MCP relay counts
/// an app's aggregate calls of the day this way.
pub fn count_in(db: &Connection, conversation: &str, paths: &[&str]) -> Result<u32> {
    let mut total = 0u32;
    let mut query =
        db.prepare_cached("SELECT count(*) FROM ai_egress WHERE conversation_id = ?1 AND path = ?2")?;
    for path in paths {
        let n: i64 = query.query_row(params![conversation, path], |r| r.get(0))?;
        total += n.max(0) as u32;
    }
    Ok(total)
}

/// One row as Settings lists it. The body is left out; `body` reads it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Listed {
    pub id: i64,
    pub at: i64,
    pub destination: String,
    pub path: String,
    pub bytes: u64,
    pub requested_model: Option<String>,
    pub served_model: Option<String>,
    pub provider: Option<String>,
    pub generation: Option<String>,
    pub status: String,
    pub code: Option<String>,
    pub tools: String,
    pub suppressed: u32,
    pub redactions: String,
    pub cost: Option<f64>,
    pub reserve: f64,
    pub retry: bool,
    pub conversation: Option<String>,
    pub turn: Option<String>,
    /// Written by another device, such as rows a restored backup brought. They don't count here.
    pub other_device: bool,
}

const LISTED: &str =
    "SELECT id, at, destination, path, length(CAST(coalesce(body, '') AS BLOB)), requested_model,
    served_model, provider, generation, status, code, tools, suppressed, redactions, cost, reserve, retry,
    conversation_id, turn, device_id <> ?1 FROM ai_egress";

fn listed(r: &rusqlite::Row) -> rusqlite::Result<Listed> {
    Ok(Listed {
        id: r.get(0)?,
        at: r.get(1)?,
        destination: r.get(2)?,
        path: r.get(3)?,
        bytes: r.get::<_, i64>(4)?.max(0) as u64,
        requested_model: r.get(5)?,
        served_model: r.get(6)?,
        provider: r.get(7)?,
        generation: r.get(8)?,
        status: r.get(9)?,
        code: r.get(10)?,
        tools: r.get(11)?,
        suppressed: r.get(12)?,
        redactions: r.get(13)?,
        cost: r.get(14)?,
        reserve: r.get(15)?,
        retry: r.get(16)?,
        conversation: r.get(17)?,
        turn: r.get(18)?,
        other_device: r.get(19)?,
    })
}

/// The newest rows first, `limit` of them after skipping `offset`. `blocked` keeps only blocked requests.
pub fn list(db: &Connection, blocked: bool, limit: u32, offset: u32) -> Result<Vec<Listed>> {
    let filter = if blocked { " WHERE status = 'blocked'" } else { "" };
    let sql = format!("{LISTED}{filter} ORDER BY at DESC, id DESC LIMIT ?2 OFFSET ?3");
    let mut query = db.prepare_cached(&sql)?;
    let found = query.query_map(params![device(db)?, limit, offset], listed)?;
    Ok(found.collect::<rusqlite::Result<_>>()?)
}

/// The rows of one answer, oldest first.
pub fn of_turn(db: &Connection, turn: &str) -> Result<Vec<Listed>> {
    let sql = format!("{LISTED} WHERE turn = ?2 ORDER BY at, id");
    let mut query = db.prepare_cached(&sql)?;
    let found = query.query_map(params![device(db)?, turn], listed)?;
    Ok(found.collect::<rusqlite::Result<_>>()?)
}

/// The exact bytes one request carried, in token form. A blocked row has none.
pub fn body(db: &Connection, id: i64) -> Result<Option<String>> {
    db.prepare_cached("SELECT body FROM ai_egress WHERE id = ?1")?
        .query_row([id], |r| r.get(0))
        .optional()?
        .ok_or(AppError::NotFound)
}

/// Removes rows older than `before`. Their months' spend stays in `ai_usage`.
pub fn purge(db: &Connection, before: i64) -> Result<usize> {
    Ok(db.prepare_cached("DELETE FROM ai_egress WHERE at < ?1")?.execute([before])?)
}

/// "Delete all": removes every row. A reserve that still counts moves into its month's spend first, so
/// deleting the record can't free room under the cap.
pub fn delete_all(db: &mut Connection) -> Result<usize> {
    let tx = db.transaction()?;
    tx.execute(
        &format!(
            "INSERT INTO ai_usage (month, device_id, cost, requests)
             SELECT month, device_id, sum(reserve), 0 FROM ai_egress
             WHERE cost IS NULL AND status IN {HOLDING} AND month <> '' GROUP BY month, device_id
             ON CONFLICT (month, device_id) DO UPDATE SET cost = cost + excluded.cost"
        ),
        [],
    )?;
    let removed = tx.execute("DELETE FROM ai_egress", [])?;
    tx.commit()?;
    Ok(removed)
}

/// Makes every new `ai_egress` row fail, as a full disk or a broken vault would.
#[cfg(test)]
pub fn refuse_inserts(db: &Connection) {
    db.execute_batch(
        "CREATE TEMP TRIGGER refuse_egress BEFORE INSERT ON main.ai_egress
         BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .unwrap();
}

/// Makes every change to an `ai_egress` row fail.
#[cfg(test)]
pub fn refuse_updates(db: &Connection) {
    db.execute_batch(
        "CREATE TEMP TRIGGER refuse_egress_update BEFORE UPDATE ON main.ai_egress
         BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .unwrap();
}

/// Gives the rows and the spend another device's id, as a backup restored from another device holds.
#[cfg(test)]
pub fn hand_to_other_device(db: &Connection, device: &str) {
    db.execute("UPDATE ai_egress SET device_id = ?1", [device]).unwrap();
    db.execute("UPDATE ai_usage SET device_id = ?1", [device]).unwrap();
}

/// Adds spend that replies reported, for this device.
#[cfg(test)]
pub fn add_spend(db: &Connection, month: &str, cost: f64) {
    db.execute(
        "INSERT INTO ai_usage (month, device_id, cost, requests) VALUES (?1, ?2, ?3, 1)
         ON CONFLICT (month, device_id) DO UPDATE SET cost = cost + excluded.cost",
        params![month, device(db).unwrap(), cost],
    )
    .unwrap();
}

/// Moves a row back in time.
#[cfg(test)]
pub fn set_at(db: &Connection, id: i64, at: i64) {
    db.execute("UPDATE ai_egress SET at = ?2 WHERE id = ?1", [id, at]).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::db::memory;

    fn row(month: &str, reserve: f64) -> New<'_> {
        New {
            at: 1_800_000_000,
            month,
            destination: "openrouter",
            path: "/api/v1/chat/completions",
            body: Some("{}"),
            routing: None,
            requested_model: Some("test/model"),
            status: "prepared",
            code: None,
            suppressed: 0,
            redactions: "{}",
            reserve,
            retry: false,
            conversation: None,
            turn: None,
        }
    }

    #[test]
    fn the_new_columns_are_there_and_the_status_is_checked() {
        let mut db = memory();
        let id = reserve(&mut db, &row("2026-12", 0.5), 5.0).unwrap().unwrap();
        assert!(db.execute("UPDATE ai_egress SET status = 'gone' WHERE id = ?1", [id]).is_err());
        assert_eq!(spend(&db, "2026-12").unwrap(), Spend { settled: 0.0, held: 0.5, requests: 0 });
    }

    #[test]
    fn a_reported_cost_replaces_the_reserve_and_settles_once() {
        let mut db = memory();
        let id = reserve(&mut db, &row("2026-12", 0.5), 5.0).unwrap().unwrap();
        mark_sent(&db, id).unwrap();
        assert!(mark_sent(&db, id).is_err(), "only a prepared row is handed over");
        let end = Settle { status: "response_received", cost: Some(0.01), ..Default::default() };
        settle(&mut db, id, &end).unwrap();
        settle(&mut db, id, &end).unwrap();
        assert_eq!(spend(&db, "2026-12").unwrap(), Spend { settled: 0.01, held: 0.0, requests: 1 });
    }

    #[test]
    fn delete_all_keeps_held_reserves_in_the_spend() {
        let mut db = memory();
        let held = reserve(&mut db, &row("2026-12", 0.25), 5.0).unwrap().unwrap();
        settle(&mut db, held, &Settle { status: "delivery_unknown", ..Default::default() }).unwrap();
        let paid = reserve(&mut db, &row("2026-12", 0.25), 5.0).unwrap().unwrap();
        settle(&mut db, paid, &Settle { status: "response_received", cost: Some(0.5), ..Default::default() })
            .unwrap();
        assert_eq!(spend(&db, "2026-12").unwrap().total(), 0.75);
        assert_eq!(delete_all(&mut db).unwrap(), 2);
        assert!(list(&db, false, 10, 0).unwrap().is_empty());
        assert_eq!(spend(&db, "2026-12").unwrap().total(), 0.75);
    }

    #[test]
    fn the_list_pages_past_its_first_page() {
        let mut db = memory();
        let ids: Vec<i64> =
            (0..5).map(|_| reserve(&mut db, &row("2026-12", 0.01), 5.0).unwrap().unwrap()).collect();
        let page =
            |offset| list(&db, false, 2, offset).unwrap().into_iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(page(0), [ids[4], ids[3]]);
        assert_eq!(page(2), [ids[2], ids[1]]);
        assert_eq!(page(4), [ids[0]]);
    }

    #[test]
    fn rows_left_mid_flight_become_unknown_and_keep_their_reserve() {
        let mut db = memory();
        let old = reserve(&mut db, &row("2026-12", 0.25), 5.0).unwrap().unwrap();
        set_at(&db, old, 1_000);
        let new = reserve(&mut db, &row("2026-12", 0.25), 5.0).unwrap().unwrap();
        assert_eq!(unknown_since(&db, 2_000).unwrap(), 1);
        let statuses: Vec<_> =
            list(&db, false, 10, 0).unwrap().into_iter().map(|r| (r.id, r.status)).collect();
        assert_eq!(statuses, [(new, "prepared".to_owned()), (old, "delivery_unknown".to_owned())]);
        assert_eq!(spend(&db, "2026-12").unwrap().held, 0.5);
    }
}
