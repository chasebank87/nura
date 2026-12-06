//! Invented CMS plan data for tests outside this module, such as the assistant's, which may hold no SQL.

use rusqlite::Connection;

/// A loaded plan year. `pbp` says whether PBP benefits came with it.
pub fn dataset(db: &Connection, year: i64, release: &str, pbp: bool) {
    db.execute(
        "INSERT INTO cms_dataset (plan_year, source, release, imported_at, origin, files, pbp)
            VALUES (?1, 'CANARY_SOURCE_FILE.zip', ?2, unixepoch(), 'file', '[]', ?3)",
        (year, release, pbp),
    )
    .unwrap();
}

/// One plan with its detail row. `id` is contract, plan and segment.
#[allow(clippy::too_many_arguments)]
pub fn plan(
    db: &Connection,
    year: i64,
    id: [&str; 3],
    name: &str,
    carrier: &str,
    kind: &str,
    premium: Option<i64>,
    plan_type: &str,
    snp: Option<&str>,
) {
    db.execute(
        "INSERT INTO cms_plan VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        (year, id[0], id[1], id[2], name, carrier, kind, premium),
    )
    .unwrap();
    db.execute(
        "INSERT INTO cms_plan_detail VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, 1)",
        (year, id[0], id[1], id[2], plan_type, snp, kind == "drug"),
    )
    .unwrap();
}

/// A plan sold in a county.
pub fn area(db: &Connection, year: i64, id: [&str; 3], county: &str) {
    db.execute("INSERT INTO cms_area VALUES (?1, ?2, ?3, ?4, ?5)", (year, id[0], id[1], id[2], county))
        .unwrap();
}

/// One stored figure of a plan.
pub fn figure(
    db: &Connection,
    year: i64,
    id: [&str; 3],
    key: &str,
    kind: &str,
    low: Option<i64>,
    note: Option<&str>,
) {
    db.execute(
        "INSERT INTO cms_figure VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, NULL, ?8,
            'CANARY_SOURCE_FILE.csv', 'Example Column')",
        (year, id[0], id[1], id[2], key, kind, low, note),
    )
    .unwrap();
}
