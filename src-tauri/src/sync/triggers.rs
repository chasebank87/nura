//! The SQL that captures writes. Each synced table gets `AFTER INSERT`, `AFTER UPDATE` and `AFTER DELETE`
//! triggers that stamp the changed columns in `sync_row`, inside the transaction that wrote the data.
//!
//! The triggers are TEMP triggers, made on each connection while sync is on. A TEMP trigger may read the
//! connection's `sync_ctx` table, which holds the batch and the remote-apply state, and a vault with sync
//! off has no triggers at all, so its writes cost what they did before.

use super::classes::{Class, Key, PURGED, Rows, SYNCED, Table, register};

/// Per-connection state that the triggers read. One row, always present.
pub const CONTEXT: &str = "
CREATE TEMP TABLE IF NOT EXISTS sync_ctx (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    batch TEXT, label TEXT,
    remote INTEGER NOT NULL DEFAULT 0, tbl TEXT, row_id TEXT, clocks TEXT
);
INSERT OR IGNORE INTO temp.sync_ctx (id) VALUES (1);";

/// The name of a row, built from `row`, which is `NEW`, `OLD` or a table alias.
fn key(table: &Table, row: &str) -> String {
    match table.key {
        Key::Column(c) => format!("{row}.{c}"),
        Key::Pair(a, b) => format!("{row}.{a} || '/' || {row}.{b}"),
    }
}

/// The condition for rows that sync, when only some do.
fn filter(table: &Table, row: &str) -> Option<String> {
    let Rows::Keys(keys) = table.rows else { return None };
    let key = key(table, row);
    let tests: Vec<String> = keys
        .iter()
        .map(|k| match k.strip_suffix('*') {
            Some(start) => format!("substr({key}, 1, {}) = '{start}'", start.len()),
            None => format!("{key} = '{k}'"),
        })
        .collect();
    Some(format!("({})", tests.join(" OR ")))
}

/// Columns that get clocks, with the condition under which a derived one does.
fn stamped(table: &Table) -> impl Iterator<Item = (&'static str, Class)> + '_ {
    table.columns.iter().copied().filter(|(_, class)| *class != Class::Device)
}

/// Arguments for `nura_stamp`: each column's clock name and whether it changed.
fn flags(table: &Table, changed: impl Fn(&str, Class) -> String) -> String {
    stamped(table)
        .map(|(column, class)| format!("'{}', {}", register(column), changed(column, class)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A new row: every column counts, and derived ones only while the status is pinned.
fn inserted(table: &Table, row: &str) -> String {
    flags(table, |_, class| match class {
        Class::Derived => format!("{row}.status_pinned = 1"),
        _ => "1".into(),
    })
}

/// Whether an update changed a column's clock. A derived column counts only while the status is pinned,
/// and it counts when the pin is set, because its value starts to sync then.
fn changed(column: &str, class: Class) -> String {
    match class {
        Class::Derived => format!(
            "(NEW.status_pinned = 1 AND (OLD.{column} IS NOT NEW.{column} OR OLD.status_pinned IS NOT NEW.status_pinned))"
        ),
        _ => format!("OLD.{column} IS NOT NEW.{column}"),
    }
}

fn updated(table: &Table) -> String {
    flags(table, changed)
}

/// Writes the stamp. In remote mode the row being applied keeps the newer of each local and remote clock
/// (only it has `dirty = 0` in `excluded`), and stays clean.
fn stamp(table: &Table, row: &str, clocks: &str) -> String {
    let name = table.name;
    let key = key(table, row);
    let remote = format!("c.remote = 1 AND c.tbl = '{name}' AND c.row_id = {key}");
    format!(
        "INSERT INTO sync_row (tbl, row_id, dirty, clocks, last_batch, last_label)
        SELECT '{name}', {key}, CASE WHEN {remote} THEN 0 ELSE 1 END,
            CASE WHEN {remote} THEN c.clocks ELSE coalesce({clocks}, '{{}}') END, c.batch, c.label
        FROM temp.sync_ctx c WHERE true
        ON CONFLICT (tbl, row_id) DO UPDATE SET dirty = max(sync_row.dirty, excluded.dirty),
            clocks = CASE WHEN excluded.dirty = 0 THEN nura_clocks_max(sync_row.clocks, excluded.clocks)
                ELSE json_patch(sync_row.clocks, excluded.clocks) END,
            last_batch = excluded.last_batch, last_label = excluded.last_label;
        UPDATE sync_meta SET hlc_last = nura_hlc_last() WHERE hlc_last < nura_hlc_last();"
    )
}

fn when(conditions: impl IntoIterator<Item = Option<String>>) -> String {
    let all: Vec<String> = conditions.into_iter().flatten().collect();
    if all.is_empty() { String::new() } else { format!("WHEN {}", all.join(" AND ")) }
}

/// Makes the three triggers of one table.
pub fn create(table: &Table) -> String {
    let name = table.name;
    let mut sql = format!(
        "CREATE TEMP TRIGGER IF NOT EXISTS sync_{name}_insert AFTER INSERT ON main.{name} {}
        BEGIN {} END;",
        when([filter(table, "NEW")]),
        stamp(table, "NEW", &format!("nura_stamp({})", inserted(table, "NEW"))),
    );
    if table.rows != Rows::InsertOnly {
        // A derived column's condition reads `status_pinned`, which is itself a synced column. The trigger
        // fires exactly when `nura_stamp` has a column to stamp.
        let columns: Vec<&str> = stamped(table).map(|(c, _)| c).collect();
        let any_changed = stamped(table).map(|(c, class)| changed(c, class)).collect::<Vec<_>>().join(" OR ");
        sql += &format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS sync_{name}_update AFTER UPDATE OF {} ON main.{name} {}
            BEGIN {} END;",
            columns.join(", "),
            when([filter(table, "NEW"), Some(format!("({any_changed})"))]),
            stamp(table, "NEW", &format!("nura_stamp({})", updated(table))),
        );
    }
    sql += &format!(
        "CREATE TEMP TRIGGER IF NOT EXISTS sync_{name}_delete AFTER DELETE ON main.{name} {}
        BEGIN {} END;",
        when([filter(table, "OLD")]),
        stamp(table, "OLD", &format!("nura_stamp('{PURGED}', 1)")),
    );
    sql
}

pub fn create_all() -> String {
    SYNCED.iter().map(create).collect()
}

/// Stamps every row that has no stamp yet, as the first upload when sync is turned on.
pub fn seed_all() -> String {
    SYNCED
        .iter()
        .map(|table| {
            let name = table.name;
            format!(
                "INSERT INTO sync_row (tbl, row_id, dirty, clocks)
                SELECT '{name}', {}, 1, coalesce(nura_stamp({}), '{{}}') FROM main.{name} r {}
                ON CONFLICT (tbl, row_id) DO NOTHING;",
                key(table, "r"),
                inserted(table, "r"),
                filter(table, "r").map_or_else(|| "WHERE true".into(), |f| format!("WHERE {f}")),
            )
        })
        .chain(["UPDATE sync_meta SET hlc_last = nura_hlc_last() WHERE hlc_last < nura_hlc_last();".into()])
        .collect()
}
