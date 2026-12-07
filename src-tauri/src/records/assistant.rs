//! The assistant's rows: conversations, messages, handles, charts, the release ledger and saved insights.
//! `src/ai/` holds no SQL, so the handle map and the tools keep their rows through these functions. They
//! read and write ids, kinds and the assistant's own values. They never return a record's fields.

use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{Batch, Receipt, Row, count, rows, settings};
use crate::{
    error::{AppError, Reason, Result, invalid},
    row,
};

pub const CONVERSATION: &str = "ai_conversation";
pub const MESSAGE: &str = "ai_message";
pub const HANDLE: &str = "ai_handle";
pub const CHART: &str = "ai_chart";
pub const RELEASE: &str = "ai_release";
pub const INSIGHT: &str = "ai_insight";

/// The characters after a handle's prefix: lower-case base32.
const CODE: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Six base32 characters from six bytes. 256 is a multiple of 32, so every character is equally likely.
pub fn code_of(bytes: [u8; 6]) -> [u8; 6] {
    bytes.map(|b| CODE[usize::from(b % 32)])
}

/// Starts a conversation. `public_only` marks one opened from a comparison card.
pub fn start(batch: &Batch, public_only: bool) -> Result<String> {
    batch.create(CONVERSATION, row! { "public_only" => public_only })
}

/// What a conversation allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flags {
    pub has_person: bool,
    pub public_only: bool,
}

/// The flags of a live conversation. One in Trash or gone is `NotFound`.
pub fn flags(db: &Connection, conversation: &str) -> Result<Flags> {
    let row = super::live(db, CONVERSATION, conversation)?;
    Ok(Flags { has_person: row["has_person"] == 1, public_only: row["public_only"] == 1 })
}

/// Marks a conversation as being about one person. It is never cleared.
pub fn mark_has_person(batch: &Batch, conversation: &str) -> Result<()> {
    batch.update(CONVERSATION, conversation, &row! { "has_person" => true }, None).map(drop)
}

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    Tool,
}

impl Role {
    fn text(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
    }
}

/// Adds a message in its canonical parts to a live conversation. It is never changed after this.
pub fn add_message(
    batch: &Batch,
    conversation: &str,
    role: Role,
    parts: &Value,
    cost: Option<f64>,
) -> Result<String> {
    super::live(&batch.tx, CONVERSATION, conversation)?;
    batch.create(
        MESSAGE,
        row! { "conversation_id" => conversation, "role" => role.text(), "parts" => parts.to_string(), "cost" => cost },
    )
}

/// One stored message: who wrote it, its canonical parts as JSON, and what it cost.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: String,
    pub role: String,
    pub parts: Value,
    pub cost: Option<f64>,
    pub created_at: i64,
}

/// The live messages of a conversation, in the order this device stored them.
pub fn messages(db: &Connection, conversation: &str) -> Result<Vec<Message>> {
    let found = rows(
        db,
        "SELECT id, role, parts, cost, created_at FROM ai_message WHERE conversation_id = ?1 AND deleted_at IS NULL
         ORDER BY created_at, rowid",
        [conversation],
    )?;
    found
        .into_iter()
        .map(|r| {
            Ok(Message {
                id: r["id"].as_str().unwrap_or_default().to_owned(),
                role: r["role"].as_str().unwrap_or_default().to_owned(),
                parts: serde_json::from_str(r["parts"].as_str().unwrap_or("null"))
                    .map_err(|_| AppError::Storage)?,
                cost: r["cost"].as_f64(),
                created_at: r["created_at"].as_i64().unwrap_or(0),
            })
        })
        .collect()
}

/// A live conversation's local title, if it has one yet.
pub fn title(db: &Connection, conversation: &str) -> Result<Option<String>> {
    let row = super::live(db, CONVERSATION, conversation)?;
    Ok(row.get("title").and_then(Value::as_str).map(str::to_owned))
}

/// Gives a conversation its title, made on the device from its first redacted message. A title already
/// there stays.
pub fn set_title(batch: &Batch, conversation: &str, title: &str) -> Result<()> {
    if self::title(&batch.tx, conversation)?.is_some() {
        return Ok(());
    }
    batch.update(CONVERSATION, conversation, &row! { "title" => title }, None).map(drop)
}

/// Whether any row of the conversation, in Trash or not, other than `except`, has this handle.
fn taken(db: &Connection, conversation: &str, handle: &str, except: Option<&str>) -> Result<bool> {
    let sql = "SELECT 1 FROM ai_handle WHERE conversation_id = ?1 AND handle = ?2 AND id IS NOT ?3";
    Ok(db.prepare_cached(sql)?.exists(rusqlite::params![conversation, handle, except])?)
}

/// Whether the conversation already has this handle.
pub fn handle_taken(db: &Connection, conversation: &str, handle: &str) -> Result<bool> {
    taken(db, conversation, handle, None)
}

/// Stores a handle. `row` holds every column but the bookkeeping ones.
pub fn add_handle(batch: &Batch, row: Row) -> Result<String> {
    batch.create(HANDLE, row)
}

/// The live row of a handle in one conversation. A handle of another conversation is `None`, and so is a
/// name that a sync repair took from another handle: earlier messages use it for two different rows.
pub fn handle(db: &Connection, conversation: &str, handle: &str) -> Result<Option<Row>> {
    let found = rows(
        db,
        "SELECT * FROM ai_handle WHERE conversation_id = ?1 AND handle = ?2 AND deleted_at IS NULL
             AND NOT EXISTS (SELECT 1 FROM ai_handle o WHERE o.conversation_id = ?1 AND o.former = ?2)",
        [conversation, handle],
    )?;
    Ok(found.into_iter().next())
}

/// A new name for a handle that lost its name to another in a sync repair. `row` holds the handle's
/// conversation and kind. The name comes from the row's id, so every device that makes the same repair
/// picks the same one.
pub fn free_handle(db: &Connection, row: &Row, id: &str) -> Result<String> {
    let text = |name: &str| row.get(name).and_then(Value::as_str).ok_or(AppError::Storage);
    let (conversation, kind) = (text("conversation_id")?, text("kind")?);
    for round in 0u32..1000 {
        let digest = Sha256::new().chain_update(id.as_bytes()).chain_update(round.to_be_bytes()).finalize();
        let bytes: [u8; 6] = digest[..6].try_into().map_err(|_| AppError::Storage)?;
        let code = code_of(bytes);
        let name = format!("{kind}_{}", std::str::from_utf8(&code).map_err(|_| AppError::Storage)?);
        if !taken(db, conversation, &name, Some(id))? {
            return Ok(name);
        }
    }
    Err(AppError::Storage)
}

/// Stores the exact figures of a chart handle.
pub fn add_chart(batch: &Batch, handle: &str, figures: &Value, as_of: &str) -> Result<String> {
    batch.create(CHART, row! { "handle_id" => handle, "figures" => figures.to_string(), "as_of" => as_of })
}

/// The live figures of a chart handle and the date they are as of.
pub fn chart(db: &Connection, handle: &str) -> Result<Option<(Value, String)>> {
    let found = rows(
        db,
        "SELECT figures, as_of FROM ai_chart WHERE handle_id = ?1 AND deleted_at IS NULL ORDER BY created_at, id",
        [handle],
    )?;
    let Some(row) = found.into_iter().next() else { return Ok(None) };
    let figures =
        serde_json::from_str(row["figures"].as_str().unwrap_or_default()).map_err(|_| AppError::Storage)?;
    Ok(Some((figures, row["as_of"].as_str().unwrap_or_default().to_owned())))
}

/// Which release ledger a cell goes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ledger<'a> {
    Conversation(&'a str),
    /// The weekly digest's own ledger, by ISO week.
    Digest(&'a str),
}

/// Records a released cell under its key. A digest's cell has an id made from its week and key, so two
/// devices that build the same week write the same row.
pub fn release(batch: &Batch, ledger: Ledger, key: &str, value: &Value) -> Result<String> {
    match ledger {
        Ledger::Conversation(id) => batch.create(
            RELEASE,
            row! { "conversation_id" => id, "cell_key" => key, "value" => value.to_string() },
        ),
        Ledger::Digest(week) => {
            let id = super::automatic_id(&["ai-release", week, key]);
            let row =
                row! { "id" => id, "digest_week" => week, "cell_key" => key, "value" => value.to_string() };
            super::create_automatic(batch, RELEASE, row)?;
            Ok(id)
        }
    }
}

/// The live cells of a ledger as (key, value) text, oldest first.
pub fn released(db: &Connection, ledger: Ledger) -> Result<Vec<(String, String)>> {
    let (column, value) = match ledger {
        Ledger::Conversation(id) => ("conversation_id", id),
        Ledger::Digest(week) => ("digest_week", week),
    };
    let sql = format!(
        "SELECT cell_key, value FROM ai_release WHERE {column} = ?1 AND deleted_at IS NULL ORDER BY created_at, id"
    );
    let found = rows(db, &sql, [value])?;
    Ok(found
        .into_iter()
        .filter_map(|r| Some((r["cell_key"].as_str()?.to_owned(), r["value"].as_str()?.to_owned())))
        .collect())
}

/// The snapshot a conversation reads: its id, its two cuts and the watermarks of the device that pinned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned {
    pub snapshot_id: String,
    pub week_cut: String,
    pub day_cut: String,
    pub watermark: String,
}

/// The snapshot a live conversation is pinned to, or `None` before its first book tool.
pub fn pinned(db: &Connection, conversation: &str) -> Result<Option<Pinned>> {
    let row = super::live(db, CONVERSATION, conversation)?;
    let text = |name: &str| row.get(name).and_then(Value::as_str).map(str::to_owned);
    Ok(match (text("snapshot_id"), text("week_cut"), text("day_cut")) {
        (Some(snapshot_id), Some(week_cut), Some(day_cut)) => {
            Some(Pinned { snapshot_id, week_cut, day_cut, watermark: text("watermark").unwrap_or_default() })
        }
        _ => None,
    })
}

/// Pins a conversation to a snapshot. It syncs with the conversation, so every device reads the same one.
pub fn pin(batch: &Batch, conversation: &str, pinned: &Pinned) -> Result<()> {
    let patch = row! {
        "snapshot_id" => pinned.snapshot_id,
        "week_cut" => pinned.week_cut,
        "day_cut" => pinned.day_cut,
        "watermark" => pinned.watermark,
    };
    batch.update(CONVERSATION, conversation, &patch, None).map(drop)
}

/// This device's copy of the aggregate projections at a cut, as (watermark, projections). `kind` is `week`
/// or `day`.
pub fn snapshot(db: &Connection, cut: &str, kind: &str) -> Result<Option<(String, String)>> {
    let found = rows(
        db,
        "SELECT watermark, projections FROM ai_snapshot WHERE cut = ?1 AND cut_kind = ?2",
        [cut, kind],
    )?;
    Ok(found
        .into_iter()
        .next()
        .and_then(|r| Some((r["watermark"].as_str()?.to_owned(), r["projections"].as_str()?.to_owned()))))
}

/// Keeps a copy for a cut. A cut has one copy on each device: a second write changes nothing.
pub fn keep_snapshot(
    db: &Connection,
    cut: &str,
    kind: &str,
    watermark: &str,
    projections: &str,
) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO ai_snapshot (cut, cut_kind, watermark, projections) VALUES (?1, ?2, ?3, ?4)",
        [cut, kind, watermark, projections],
    )?;
    Ok(())
}

/// Removes the copies of one kind whose cut is before `before`. Returns how many.
pub fn drop_snapshots(db: &Connection, kind: &str, before: &str) -> Result<usize> {
    Ok(db.execute("DELETE FROM ai_snapshot WHERE cut_kind = ?1 AND cut < ?2", [kind, before])?)
}

/// Removes every copy that holds this record id, so a purged record's projected columns (a county, a birth
/// date, a status) don't outlive it. A conversation pinned to such a copy gets `stale`. Returns how many.
pub fn drop_snapshots_holding(db: &Connection, id: &str) -> Result<usize> {
    Ok(db.execute("DELETE FROM ai_snapshot WHERE instr(projections, ?1) > 0", [format!("\"{id}\"")])?)
}

/// Removes every copy, for a device where neither the assistant nor the weekly insights are on.
pub fn drop_all_snapshots(db: &Connection) -> Result<usize> {
    Ok(db.execute("DELETE FROM ai_snapshot", [])?)
}

/// Whether a live record of a record table has this id.
pub fn is_live(db: &Connection, table: &str, id: &str) -> Result<bool> {
    let sql = format!("SELECT count(*) FROM {} WHERE id = ?1 AND deleted_at IS NULL", super::known(table)?);
    Ok(count(db, &sql, [id])? > 0)
}

/// Whether an event is a meeting with a customer: one is an attendee, one of their policies is linked to
/// it, or an activity or task links it to a customer or a policy.
pub fn meeting_with_customer(db: &Connection, event: &str) -> Result<bool> {
    let sql = "SELECT count(*) FROM event e WHERE e.id = ?1 AND e.kind = 'meeting' AND (
        EXISTS (SELECT 1 FROM event_attendee x WHERE x.event_id = e.id AND x.customer_id IS NOT NULL AND x.deleted_at IS NULL)
        OR EXISTS (SELECT 1 FROM event_policy x WHERE x.event_id = e.id AND x.deleted_at IS NULL)
        OR EXISTS (SELECT 1 FROM activity x WHERE x.event_id = e.id AND (x.customer_id IS NOT NULL OR x.policy_id IS NOT NULL)
            AND x.deleted_at IS NULL)
        OR EXISTS (SELECT 1 FROM task x WHERE x.event_id = e.id AND (x.customer_id IS NOT NULL OR x.policy_id IS NOT NULL)
            AND x.deleted_at IS NULL))";
    Ok(count(db, sql, [event])? > 0)
}

/// Whether a document is linked to a customer, directly or through one of their policies.
pub fn document_with_customer(db: &Connection, document: &str) -> Result<bool> {
    let sql = "SELECT count(*) FROM document_link WHERE document_id = ?1 AND kind IN ('customer', 'policy')
        AND deleted_at IS NULL";
    Ok(count(db, sql, [document])? > 0)
}

/// Puts a conversation in Trash with its messages, handles, charts, comparisons and ledger rows, in one batch.
pub fn delete_conversation(db: &mut Connection, conversation: &str) -> Result<Receipt> {
    delete_as(db, conversation, "Delete conversation")
}

fn delete_as(db: &mut Connection, conversation: &str, label: &str) -> Result<Receipt> {
    let batch = Batch::begin(db, label)?;
    super::live(&batch.tx, CONVERSATION, conversation)?;
    for handle in super::ids(&batch.tx, HANDLE, "conversation_id", conversation)? {
        batch.trash_where(CHART, "handle_id", &handle)?;
    }
    for table in [HANDLE, MESSAGE, RELEASE, COMPARISON] {
        batch.trash_where(table, "conversation_id", conversation)?;
    }
    batch.trash(CONVERSATION, conversation)?;
    batch.commit(None)
}

/// A conversation in the panel's history.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Listed {
    pub id: String,
    pub title: Option<String>,
    pub pinned: bool,
    pub public_only: bool,
    /// When its last message was stored, or when it started.
    pub updated: i64,
}

/// The live conversations that have a message, pinned first, then the newest. `search` matches the local
/// title, ignoring case.
pub fn conversations(db: &Connection, search: &str) -> Result<Vec<Listed>> {
    let found = rows(
        db,
        "SELECT c.id, c.title, c.pinned, c.public_only, max(c.created_at, coalesce(
            (SELECT max(m.created_at) FROM ai_message m WHERE m.conversation_id = c.id AND m.deleted_at IS NULL), 0))
            AS last
         FROM ai_conversation c
         WHERE c.deleted_at IS NULL
           AND EXISTS (SELECT 1 FROM ai_message m WHERE m.conversation_id = c.id AND m.deleted_at IS NULL)
           AND (?1 = '' OR instr(lower(coalesce(c.title, '')), lower(?1)) > 0)
         ORDER BY c.pinned DESC, last DESC, c.id
         LIMIT 200",
        [search.trim()],
    )?;
    Ok(found
        .into_iter()
        .map(|r| Listed {
            id: r["id"].as_str().unwrap_or_default().to_owned(),
            title: r["title"].as_str().map(str::to_owned),
            pinned: r["pinned"] == 1,
            public_only: r["public_only"] == 1,
            updated: r["last"].as_i64().unwrap_or(0),
        })
        .collect())
}

/// Pins a conversation to the top of the history, or unpins it.
pub fn set_pinned(db: &mut Connection, conversation: &str, pinned: bool) -> Result<()> {
    let batch = Batch::begin(db, if pinned { "Pin conversation" } else { "Unpin conversation" })?;
    super::live(&batch.tx, CONVERSATION, conversation)?;
    batch.update(CONVERSATION, conversation, &row! { "pinned" => pinned }, None)?;
    batch.commit(None).map(drop)
}

/// Puts every conversation in Trash, each in a batch of its own. Saved insights and digests stay.
pub fn delete_all_conversations(db: &mut Connection) -> Result<usize> {
    let all: Vec<String> = rows(db, "SELECT id FROM ai_conversation WHERE deleted_at IS NULL", [])?
        .into_iter()
        .filter_map(|r| r["id"].as_str().map(str::to_owned))
        .collect();
    for id in &all {
        delete_as(db, id, "Delete conversation")?;
    }
    Ok(all.len())
}

/// Deletes a conversation everywhere through sync, with its handles, charts and ledger, and stops its
/// answer if one is streaming. It can be undone.
#[tauri::command]
pub async fn ai_conversation_delete(shared: crate::app::App<'_>, conversation: String) -> Result<Receipt> {
    crate::ai::transport::cancel(&conversation);
    crate::app::write(&shared, move |db| delete_conversation(db, &conversation)).await
}

/// "Delete all conversations" in Settings. Saved insights and digests stay. A turn still running finds
/// its conversation gone at its next write and stores nothing more.
#[tauri::command]
pub async fn ai_conversations_delete_all(shared: crate::app::App<'_>) -> Result<usize> {
    crate::app::write(&shared, delete_all_conversations).await
}

/// The synced setting for how long conversations are kept.
pub const RETENTION: &str = "ai.retention";

/// How many days a conversation is kept after its last message, or `None` to keep it until deleted. 90
/// days unless the setting says 30, 365 or never.
pub fn retention_days(db: &Connection) -> Result<Option<i64>> {
    Ok(match settings::get(db, RETENTION)?.as_deref() {
        Some("30") => Some(30),
        Some("365") => Some(365),
        Some("never") => None,
        _ => Some(90),
    })
}

/// Deletes conversations whose last message, or whose start when they have none, is older than the
/// retention setting. Each goes in a batch of its own. Saved insights and digests stay. Returns how many.
pub fn expire(db: &mut Connection, now: i64) -> Result<usize> {
    let Some(days) = retention_days(db)? else { return Ok(0) };
    let due: Vec<String> = rows(
        db,
        "SELECT c.id FROM ai_conversation c WHERE c.deleted_at IS NULL AND max(c.created_at, coalesce(
            (SELECT max(m.created_at) FROM ai_message m WHERE m.conversation_id = c.id), 0)) <= ?1",
        [now - days * 86_400],
    )?
    .into_iter()
    .filter_map(|r| r["id"].as_str().map(str::to_owned))
    .collect();
    for id in &due {
        delete_as(db, id, "Delete old conversation")?;
    }
    Ok(due.len())
}

/// Saves an insight with its own copies of the charts it shows, so it outlives its conversation. The title
/// and body are plain text: a ⟦⟧ token would render from a conversation that may be gone.
pub fn save_insight(
    db: &mut Connection,
    title: &str,
    body: &str,
    refs: &Value,
    charts: &Value,
) -> Result<Receipt> {
    let tokens = |text: &str| text.contains(['⟦', '⟧']);
    if tokens(title) {
        return invalid("title", Reason::Format);
    }
    if tokens(body) {
        return invalid("body", Reason::Format);
    }
    // Only Nura saves insights, after the user confirms (spec §7.4), so the batch carries its label.
    let batch = Batch::begin(db, "Nura")?;
    let id = batch.create(
        INSIGHT,
        row! { "title" => title, "body" => body, "refs" => refs.to_string(), "charts" => charts.to_string() },
    )?;
    batch.commit(Some(id))
}

/// The chart copies a saved insight keeps.
pub fn insight_charts(db: &Connection, insight: &str) -> Result<Value> {
    let row = super::live(db, INSIGHT, insight)?;
    serde_json::from_str(row["charts"].as_str().unwrap_or("[]")).map_err(|_| AppError::Storage)
}

/// The id of a week's digest. Every device that builds the same week writes the same row, so two builds
/// merge field by field and the later one wins.
pub fn digest_id(week: &str) -> String {
    super::automatic_id(&["ai-digest", week])
}

pub const DIGEST: &str = "ai_digest";

/// Whether a live digest exists for a week.
pub fn has_digest(db: &Connection, week: &str) -> Result<bool> {
    is_live(db, DIGEST, &digest_id(week))
}

/// Writes a week's digest under its id. A row that is already there stays as it is.
pub fn add_digest(batch: &Batch, week: &str, findings: &Value) -> Result<String> {
    let id = digest_id(week);
    let row = row! { "id" => id, "week" => week, "findings" => findings.to_string() };
    super::create_automatic(batch, DIGEST, row)?;
    Ok(id)
}

/// A stored digest: its week, findings, narration and when it was written.
#[derive(Debug, Clone, PartialEq)]
pub struct Week {
    pub week: String,
    pub findings: Value,
    /// The narrator device's checked narration, when it has sent one.
    pub narration: Option<Value>,
    pub narrated_by: Option<String>,
    pub created_at: i64,
}

const WEEK_COLUMNS: &str = "week, findings, narration, narrated_by, created_at";

/// The live digests, newest week first, at most `limit`.
pub fn digests(db: &Connection, limit: i64) -> Result<Vec<Week>> {
    let sql =
        format!("SELECT {WEEK_COLUMNS} FROM ai_digest WHERE deleted_at IS NULL ORDER BY week DESC LIMIT ?1");
    rows(db, &sql, [limit])?.into_iter().map(week_of).collect()
}

fn week_of(r: Row) -> Result<Week> {
    let narration = match r["narration"].as_str() {
        Some(text) => Some(serde_json::from_str(text).map_err(|_| AppError::Storage)?),
        None => None,
    };
    Ok(Week {
        week: r["week"].as_str().unwrap_or_default().to_owned(),
        findings: serde_json::from_str(r["findings"].as_str().unwrap_or("[]"))
            .map_err(|_| AppError::Storage)?,
        narration,
        narrated_by: r["narrated_by"].as_str().map(str::to_owned),
        created_at: r["created_at"].as_i64().unwrap_or(0),
    })
}

/// The live digest of one week.
pub fn digest(db: &Connection, week: &str) -> Result<Option<Week>> {
    let sql = format!("SELECT {WEEK_COLUMNS} FROM ai_digest WHERE id = ?1 AND deleted_at IS NULL");
    rows(db, &sql, [digest_id(week)])?.into_iter().next().map(week_of).transpose()
}

/// Attaches the narrator's checked narration to a week's digest, with the device that sent it. It syncs
/// with the row, so other devices show it.
pub fn set_narration(batch: &Batch, week: &str, narration: &Value, device: &str) -> Result<()> {
    let patch = row! { "narration" => narration.to_string(), "narrated_by" => device };
    batch.update(DIGEST, &digest_id(week), &patch, None)?;
    Ok(())
}

pub const PLAN: &str = "ai_plan";

/// The sales plan's weekly state (Nura assistant spec §7.5, "State"): one row per ISO week, with no person
/// ids. A state is set by writing its own column, so after sync an applied week wins over a dismissed one
/// whatever the clocks say: `applied_batch` holds the approval, and `state` the newest dismiss or undo.
pub const PLAN_TABLE: &str = "
CREATE TABLE IF NOT EXISTS ai_plan (
    id TEXT PRIMARY KEY, week TEXT NOT NULL, snapshot_id TEXT,
    state TEXT NOT NULL DEFAULT 'proposed' CHECK (state IN ('proposed', 'applied', 'dismissed')), applied_batch TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;";

/// The id of a week's plan row. Every device works out the same one.
pub fn plan_id(week: &str) -> String {
    super::automatic_id(&["ai-plan", week])
}

/// A week's plan row as stored: its snapshot, state and the batch that applied it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    pub week: String,
    pub snapshot_id: Option<String>,
    pub state: String,
    pub applied_batch: Option<String>,
}

/// The live plan row of a week. None counts as proposed.
pub fn plan_row(db: &Connection, week: &str) -> Result<Option<PlanRow>> {
    let sql =
        "SELECT week, snapshot_id, state, applied_batch FROM ai_plan WHERE id = ?1 AND deleted_at IS NULL";
    Ok(rows(db, sql, [plan_id(week)])?.into_iter().next().map(|r| {
        let text = |c: &str| r[c].as_str().map(str::to_owned);
        PlanRow {
            week: text("week").unwrap_or_default(),
            snapshot_id: text("snapshot_id"),
            state: text("state").unwrap_or_else(|| "proposed".to_owned()),
            applied_batch: text("applied_batch"),
        }
    }))
}

/// Whether any live task came from a week's plan. Two devices that write the week's row offline each insert
/// it whole, so the row alone can't say an approval happened on the other one; the synced tasks can.
pub fn plan_has_tasks(db: &Connection, week: &str) -> Result<bool> {
    // A week is digits, a hyphen and a W, none of them special to LIKE.
    let sql =
        "SELECT count(*) FROM task WHERE source_kind = 'nura' AND source_ref LIKE ?1 AND deleted_at IS NULL";
    Ok(count(db, sql, [format!("%:{week}")])? > 0)
}

/// Writes a week's plan row as proposed when it has none. A row in Trash comes back proposed.
pub fn add_plan(batch: &Batch, week: &str, snapshot_id: &str) -> Result<()> {
    let row =
        row! { "id" => plan_id(week), "week" => week, "snapshot_id" => snapshot_id, "state" => "proposed" };
    super::create_automatic(batch, PLAN, row)
}

/// Changes a week's plan row, adding it first when it has none.
pub fn set_plan(batch: &Batch, week: &str, snapshot_id: &str, patch: &Row) -> Result<()> {
    add_plan(batch, week, snapshot_id)?;
    batch.update(PLAN, &plan_id(week), patch, None).map(drop)
}

pub const COMPARISON: &str = "ai_comparison";

/// Plan comparisons for a client (Nura assistant spec §7.6): the cards, display only. The customer id
/// resolves live like `ai_handle`, so a client in Trash or merged away shows as unavailable. `ranked` is
/// empty until the card is first shown and ranked on the device; `criteria` holds the model's criteria and
/// the card's own "Include special needs plans" switch.
pub const COMPARISON_TABLE: &str = "
CREATE TABLE IF NOT EXISTS ai_comparison (
    id TEXT PRIMARY KEY, handle TEXT NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES ai_conversation ON DELETE CASCADE,
    customer_id TEXT NOT NULL, county_fips TEXT, year INTEGER NOT NULL, criteria TEXT NOT NULL DEFAULT '{}',
    ranked TEXT, reasons TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS ai_comparison_conversation ON ai_comparison (conversation_id);
CREATE INDEX IF NOT EXISTS ai_comparison_customer ON ai_comparison (customer_id);";

/// A new comparison's id. The handle that points at it is minted first, in the same batch.
pub fn new_comparison_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// What a new comparison row holds.
pub struct NewComparison<'a> {
    pub id: &'a str,
    pub conversation: &'a str,
    pub handle: &'a str,
    pub customer: &'a str,
    pub year: u16,
    pub criteria: &'a Value,
}

pub fn add_comparison(batch: &Batch, c: &NewComparison) -> Result<()> {
    super::live(&batch.tx, CONVERSATION, c.conversation)?;
    let row = row! {
        "id" => c.id, "handle" => c.handle, "conversation_id" => c.conversation, "customer_id" => c.customer,
        "year" => i64::from(c.year), "criteria" => c.criteria.to_string(),
    };
    batch.create(COMPARISON, row).map(drop)
}

/// A stored comparison.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub id: String,
    pub handle: String,
    pub conversation: String,
    pub customer: String,
    pub county: Option<String>,
    pub year: u16,
    pub criteria: Value,
    pub ranked: Option<Value>,
    pub reasons: Option<Value>,
    pub created: i64,
}

/// A live comparison by id. One in Trash, or of a conversation in Trash, is `None`.
pub fn comparison(db: &Connection, id: &str) -> Result<Option<Comparison>> {
    let sql = "SELECT x.* FROM ai_comparison x JOIN ai_conversation c ON c.id = x.conversation_id
        WHERE x.id = ?1 AND x.deleted_at IS NULL AND c.deleted_at IS NULL";
    let parse = |r: &Row, c: &str| r[c].as_str().and_then(|t| serde_json::from_str::<Value>(t).ok());
    Ok(rows(db, sql, [id])?.into_iter().next().map(|r| {
        let text = |c: &str| r[c].as_str().map(str::to_owned);
        Comparison {
            id: text("id").unwrap_or_default(),
            handle: text("handle").unwrap_or_default(),
            conversation: text("conversation_id").unwrap_or_default(),
            customer: text("customer_id").unwrap_or_default(),
            county: text("county_fips"),
            year: r["year"].as_i64().and_then(|y| u16::try_from(y).ok()).unwrap_or_default(),
            criteria: parse(&r, "criteria").unwrap_or_else(|| Value::Object(Default::default())),
            ranked: parse(&r, "ranked"),
            reasons: parse(&r, "reasons"),
            created: r["created_at"].as_i64().unwrap_or_default(),
        }
    }))
}

/// Changes a comparison: its county, ranking and reasons, or its criteria.
pub fn set_comparison(batch: &Batch, id: &str, patch: &Row) -> Result<()> {
    batch.update(COMPARISON, id, patch, None).map(drop)
}

/// A client's live comparisons, newest first, from every live conversation.
pub fn comparisons_of(db: &Connection, customer: &str) -> Result<Vec<String>> {
    let sql = "SELECT x.id FROM ai_comparison x JOIN ai_conversation c ON c.id = x.conversation_id
        WHERE x.customer_id = ?1 AND x.deleted_at IS NULL AND c.deleted_at IS NULL
        ORDER BY x.created_at DESC, x.id";
    Ok(rows(db, sql, [customer])?.into_iter().filter_map(|r| r["id"].as_str().map(str::to_owned)).collect())
}

/// The newest live comparison of a conversation for a client.
pub fn comparison_in(db: &Connection, conversation: &str, customer: &str) -> Result<Option<String>> {
    let sql =
        "SELECT id FROM ai_comparison WHERE conversation_id = ?1 AND customer_id = ?2 AND deleted_at IS NULL
        ORDER BY created_at DESC, id LIMIT 1";
    Ok(rows(db, sql, [conversation, customer])?
        .into_iter()
        .next()
        .and_then(|r| r["id"].as_str().map(str::to_owned)))
}

/// The saved insights, newest first: id, title, body, refs, charts and when each was saved.
pub fn insights(db: &Connection) -> Result<Vec<Row>> {
    rows(
        db,
        "SELECT id, title, body, refs, charts, created_at FROM ai_insight WHERE deleted_at IS NULL
         ORDER BY created_at DESC, id",
        [],
    )
}

/// Every row of the assistant's synced tables as text, for tests that check nothing rendered was stored.
#[cfg(test)]
pub fn stored_text(db: &Connection) -> Result<String> {
    let mut out = String::new();
    for table in ["ai_message", "ai_handle", "ai_chart", "ai_release", "ai_conversation", "ai_comparison"] {
        for row in rows(db, &format!("SELECT * FROM {table}"), [])? {
            out.push_str(&serde_json::to_string(&row).unwrap_or_default());
        }
    }
    Ok(out)
}

/// The live records of a kind among `ids`, as (id, label), in the order given. A kind is `customer`,
/// `policy`, `task`, `event` or `attendee`. This is for the user's own screen: the label is the record's name.
/// `customer_first` is a customer's first name, or their name, in Trash or not, so a card can say whose it was.
pub fn labels(db: &Connection, kind: &str, ids: &[String]) -> Result<Vec<(String, String)>> {
    let sql = match kind {
        "customer" => "SELECT name AS label FROM customer WHERE id = ?1 AND deleted_at IS NULL",
        // The comparison card's "Before you discuss plans with John": the first name, or the name.
        "customer_first" => {
            "SELECT coalesce(nullif(trim(first_name), ''), name) AS label FROM customer WHERE id = ?1"
        }
        "policy" => {
            "SELECT p.plan_name || ', ' || c.name AS label FROM policy p JOIN customer c ON c.id = p.customer_id
             WHERE p.id = ?1 AND p.deleted_at IS NULL AND c.deleted_at IS NULL"
        }
        "task" => "SELECT title AS label FROM task WHERE id = ?1 AND deleted_at IS NULL",
        "event" => "SELECT name AS label FROM event WHERE id = ?1 AND deleted_at IS NULL",
        "attendee" => "SELECT name AS label FROM event_attendee WHERE id = ?1 AND deleted_at IS NULL",
        _ => return invalid("kind", Reason::NotAllowed),
    };
    let mut out = vec![];
    for id in ids {
        if let Some(row) = rows(db, sql, [id])?.into_iter().next() {
            out.push((id.clone(), row["label"].as_str().unwrap_or_default().to_owned()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{attempts::now, db::memory};

    fn conversation(db: &mut Connection) -> String {
        let batch = Batch::begin(db, "Start").unwrap();
        let id = start(&batch, false).unwrap();
        batch.commit(None).unwrap();
        id
    }

    fn message(db: &mut Connection, conversation: &str) -> String {
        let batch = Batch::begin(db, "Ask").unwrap();
        let id = add_message(&batch, conversation, Role::User, &serde_json::json!([{"text": "hi"}]), None)
            .unwrap();
        batch.commit(None).unwrap();
        id
    }

    #[test]
    fn a_policy_label_never_names_a_customer_in_trash() {
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let who = batch.create("customer", row! { "name" => "Synthetic Trashed" }).unwrap();
        let row = row! {
            "customer_id" => who, "plan_name" => "Example Gold", "plan_type" => "Medicare Advantage",
            "carrier" => "Example Health", "status" => "active",
        };
        let policy = batch.create("policy", row).unwrap();
        batch.commit(None).unwrap();
        let ids = [policy.clone()];
        assert_eq!(
            labels(&db, "policy", &ids).unwrap(),
            [(policy, "Example Gold, Synthetic Trashed".into())]
        );
        db.execute("UPDATE customer SET deleted_at = 1 WHERE id = ?1", [&who]).unwrap();
        assert_eq!(labels(&db, "policy", &ids).unwrap(), Vec::<(String, String)>::new());
    }

    #[test]
    fn a_message_never_changes_but_goes_to_trash_with_its_conversation() {
        let mut db = memory();
        let id = conversation(&mut db);
        let said = message(&mut db, &id);
        let batch = Batch::begin(&mut db, "Edit").unwrap();
        assert_eq!(batch.update(MESSAGE, &said, &row! { "parts" => "[]" }, None), Err(AppError::Conflict));
        assert_eq!(
            batch.update(MESSAGE, &said, &row! { "role" => "assistant" }, None),
            Err(AppError::Conflict)
        );
        drop(batch);
        let raw = db.execute("UPDATE ai_message SET cost = 1.5 WHERE id = ?1", [&said]);
        assert!(raw.is_err(), "the trigger refuses a write that skips the batch");
        delete_conversation(&mut db, &id).unwrap();
        assert!(!is_live(&db, MESSAGE, &said).unwrap());
    }

    #[test]
    fn a_message_needs_a_live_conversation() {
        let mut db = memory();
        let id = conversation(&mut db);
        delete_conversation(&mut db, &id).unwrap();
        let batch = Batch::begin(&mut db, "Ask").unwrap();
        for role in [Role::User, Role::Assistant, Role::Tool] {
            assert_eq!(add_message(&batch, &id, role, &Value::Null, None), Err(AppError::NotFound));
        }
        drop(batch);
        let live = conversation(&mut db);
        let batch = Batch::begin(&mut db, "Ask").unwrap();
        for role in [Role::User, Role::Assistant, Role::Tool] {
            let said = add_message(&batch, &live, role, &Value::Null, Some(0.001)).unwrap();
            assert_eq!(super::super::image(&batch.tx, MESSAGE, &said).unwrap()["role"], role.text());
        }
    }

    #[test]
    fn retention_reads_the_synced_setting_and_defaults_to_90_days() {
        let db = memory();
        assert_eq!(retention_days(&db).unwrap(), Some(90));
        for (value, days) in
            [("30", Some(30)), ("90", Some(90)), ("365", Some(365)), ("never", None), ("7", Some(90))]
        {
            settings::set(&db, RETENTION, value).unwrap();
            assert_eq!(retention_days(&db).unwrap(), days, "{value}");
        }
        assert!(crate::sync::classes::table("setting").unwrap().syncs_key(RETENTION));
    }

    #[test]
    fn retention_counts_from_the_last_message_and_never_keeps_everything() {
        let mut db = memory();
        let (old, recent) = (conversation(&mut db), conversation(&mut db));
        message(&mut db, &recent);
        let long_ago = now() as i64 - 100 * 86_400;
        db.execute("UPDATE ai_conversation SET created_at = ?1", [long_ago]).unwrap();
        settings::set(&db, RETENTION, "never").unwrap();
        assert_eq!(expire(&mut db, now() as i64).unwrap(), 0);
        settings::set(&db, RETENTION, "90").unwrap();
        assert_eq!(expire(&mut db, now() as i64).unwrap(), 1);
        assert!(!is_live(&db, CONVERSATION, &old).unwrap());
        assert!(is_live(&db, CONVERSATION, &recent).unwrap());
    }

    #[test]
    fn an_insight_is_plain_text() {
        let mut db = memory();
        let charts = serde_json::json!([]);
        assert_eq!(
            save_insight(&mut db, "Leads", "⟦s_abcdef.count⟧ leads", &charts, &charts).map(drop),
            Err(AppError::Invalid { field: "body", reason: Reason::Format })
        );
        let saved = save_insight(&mut db, "Leads", "More leads this month", &charts, &charts).unwrap();
        assert_eq!(insight_charts(&db, &saved.id.unwrap()).unwrap(), charts);
        // Only Nura saves insights, so undo and history show them under its label.
        let label: String =
            db.query_row("SELECT label FROM change WHERE tbl = 'ai_insight'", [], |r| r.get(0)).unwrap();
        assert_eq!(label, "Nura");
    }

    #[test]
    fn every_base32_character_can_come_out() {
        let seen: std::collections::BTreeSet<u8> = (0..=255u8).flat_map(|b| code_of([b; 6])).collect();
        assert_eq!(seen, CODE.iter().copied().collect());
    }
}
