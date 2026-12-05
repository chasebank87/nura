//! What Settings shows about sync. It lists rows by table and id only, never their contents.

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use crate::{
    app::{App, read},
    error::Result,
};

/// A fetched record that waits: its clock is too far ahead (`ahead`), or the vault refused it (`waiting`).
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Parked {
    pub table: String,
    pub row_id: String,
    pub reason: String,
    /// How far ahead of this device's clock the record's clock was, in milliseconds.
    pub ahead_ms: i64,
    /// When it was parked, in seconds since 1970.
    pub at: i64,
}

/// The last fetched clock that was more than an hour ahead: "A device's clock is wrong".
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Skew {
    pub ahead_ms: i64,
    pub at: i64,
}

/// Something sync did on its own, such as moving a child to Trash with its owner. Ids only: the page
/// names the rows from the vault.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub kind: String,
    pub table: String,
    pub row_id: String,
    /// Another row the notice names, as `table/id`, or an id for kinds that say which table.
    pub other: Option<String>,
    pub at: i64,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub enabled: bool,
    /// Rows changed here that wait to be sent.
    pub pending: u64,
    pub parked: Vec<Parked>,
    pub skew: Option<Skew>,
    pub notices: Vec<Notice>,
}

pub fn status(db: &Connection) -> Result<Status> {
    let parked = {
        let mut query =
            db.prepare_cached("SELECT tbl, row_id, reason, ahead_ms, at FROM sync_parked ORDER BY id")?;
        query
            .query_map([], |r| {
                Ok(Parked {
                    table: r.get(0)?,
                    row_id: r.get(1)?,
                    reason: r.get(2)?,
                    ahead_ms: r.get(3)?,
                    at: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    let notices = {
        let mut query =
            db.prepare_cached("SELECT kind, tbl, row_id, other, at FROM sync_notice ORDER BY id")?;
        query
            .query_map([], |r| {
                Ok(Notice {
                    kind: r.get(0)?,
                    table: r.get(1)?,
                    row_id: r.get(2)?,
                    other: r.get(3)?,
                    at: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    Ok(Status {
        enabled: super::enabled(db)?,
        pending: crate::records::count(db, "SELECT count(*) FROM sync_row WHERE dirty = 1", [])?,
        parked,
        skew: db
            .query_row("SELECT ahead_ms, at FROM sync_skew WHERE id = 1", [], |r| {
                Ok(Skew { ahead_ms: r.get(0)?, at: r.get(1)? })
            })
            .optional()?,
        notices,
    })
}

#[tauri::command]
pub async fn sync_status(shared: App<'_>) -> Result<Status> {
    read(&shared, status).await
}
