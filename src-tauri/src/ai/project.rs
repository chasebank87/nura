//! Every read the assistant makes, declared as data. A projection names a table, its columns and what the
//! values are for, and the egress map must allow that use for each column. This is the only file in
//! `src/ai/` that holds SQL.

use rusqlite::{Connection, types::Value};

use super::egress::{self, Egress};
use crate::error::{Reason, Result, invalid};

/// What a projection's values are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Counted, summed or grouped in a released aggregate.
    Aggregate,
    /// Coarse buckets about one record the user introduced.
    Brief,
    /// Public data that may go as rows.
    Reference,
}

impl Purpose {
    fn allows(self, class: Egress) -> bool {
        match self {
            Purpose::Aggregate => matches!(class, Egress::Dimension | Egress::Measure),
            Purpose::Brief => class == Egress::Coarse,
            Purpose::Reference => class == Egress::Reference,
        }
    }
}

/// One declared read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Projection {
    pub table: &'static str,
    pub columns: &'static [&'static str],
    pub use_: Purpose,
}

/// Customers for book aggregates: where they live, their age band and their status.
pub const CUSTOMERS: Projection = Projection {
    table: "customer",
    columns: &["county_fips", "birth_date", "status"],
    use_: Purpose::Aggregate,
};

/// Public CMS plans.
pub const CMS_PLANS: Projection = Projection {
    table: "cms_plan",
    columns: &["plan_year", "contract", "plan", "segment", "name", "carrier", "kind", "premium"],
    use_: Purpose::Reference,
};

/// Every declared projection. A test checks each one against the egress map.
pub const ALL: &[Projection] = &[CUSTOMERS, CMS_PLANS];

impl Projection {
    /// Why the egress map refuses this read. Empty when every column allows the use.
    pub fn problems(&self) -> Vec<String> {
        let mut out = vec![];
        if self.columns.is_empty() {
            out.push(format!("{} reads no column", self.table));
        }
        for (i, column) in self.columns.iter().enumerate() {
            let name = format!("{}.{column}", self.table);
            if self.columns[..i].contains(column) {
                out.push(format!("{name} is read twice"));
            } else if !egress::reachable(self.table, column) {
                out.push(format!("{name} is out of reach"));
            } else if !egress::uses(self.table, column).iter().any(|u| self.use_.allows(u.class)) {
                out.push(format!("{name} can't be read for {:?}", self.use_));
            }
        }
        out
    }

    /// Whether the table keeps removed rows with a `deleted_at` stamp.
    fn trashable(&self) -> bool {
        egress::table(self.table).is_some_and(|t| t.columns.iter().any(|(c, _)| *c == "deleted_at"))
    }

    /// The query for this read. Only live rows are read.
    pub fn sql(&self) -> String {
        let columns: Vec<String> = self.columns.iter().map(|c| format!("\"{c}\"")).collect();
        let live = if self.trashable() { " WHERE deleted_at IS NULL" } else { "" };
        format!("SELECT {} FROM \"{}\"{live}", columns.join(", "), self.table)
    }

    /// The rows of this read, one value per column in order. A read the egress map refuses runs nothing.
    pub fn read(&self, db: &Connection) -> Result<Vec<Vec<Value>>> {
        if !self.problems().is_empty() {
            return invalid("projection", Reason::NotAllowed);
        }
        let mut query = db.prepare_cached(&self.sql())?;
        let width = self.columns.len();
        let rows = query.query_map([], |row| (0..width).map(|i| row.get(i)).collect())?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// Reads of the schema itself, for tests in `src/ai/` that walk every table.
#[cfg(test)]
pub mod schema {
    use std::collections::BTreeSet;

    use rusqlite::Connection;

    fn names(db: &Connection, sql: &str, arg: &[&str]) -> BTreeSet<String> {
        db.prepare(sql)
            .unwrap()
            .query_map(rusqlite::params_from_iter(arg), |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// Every table, without SQLite's own.
    pub fn tables(db: &Connection) -> BTreeSet<String> {
        names(
            db,
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite!_%' ESCAPE '!'",
            &[],
        )
    }

    pub fn columns(db: &Connection, table: &str) -> BTreeSet<String> {
        names(db, "SELECT name FROM pragma_table_info(?1)", &[table])
    }

    /// Adds a column to an existing table, to show a check notices it.
    pub fn add_column(db: &Connection, table: &str, column: &str) {
        db.execute_batch(&format!("ALTER TABLE \"{table}\" ADD COLUMN \"{column}\" TEXT")).unwrap();
    }

    pub fn add_table(db: &Connection, table: &str) {
        db.execute_batch(&format!("CREATE TABLE \"{table}\" (id TEXT PRIMARY KEY)")).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{error::AppError, vault::db::memory};

    fn check(projections: &[Projection]) -> Vec<String> {
        projections.iter().flat_map(Projection::problems).collect()
    }

    #[test]
    fn every_projection_column_allows_its_use() {
        assert_eq!(check(ALL), Vec::<String>::new());
        let names = Projection { table: "customer", columns: &["name"], use_: Purpose::Aggregate };
        assert_eq!(check(&[names]), ["customer.name can't be read for Aggregate"]);
    }

    #[test]
    fn a_projection_is_refused_for_the_wrong_use_or_an_unreachable_column() {
        let p = |table, columns, use_| Projection { table, columns, use_ };
        let cases = [
            (p("customer", &["status"], Purpose::Reference), "customer.status can't be read for Reference"),
            (p("customer", &["birth_date"], Purpose::Brief), "customer.birth_date can't be read for Brief"),
            (p("cms_plan", &["name"], Purpose::Aggregate), "cms_plan.name can't be read for Aggregate"),
            (p("policy", &["allowance"], Purpose::Aggregate), "policy.allowance is out of reach"),
            (p("protected", &["last4"], Purpose::Brief), "protected.last4 is out of reach"),
            (
                p("customer", &["shoe_size"], Purpose::Aggregate),
                "customer.shoe_size can't be read for Aggregate",
            ),
            (p("ai_scratch", &["id"], Purpose::Reference), "ai_scratch.id is out of reach"),
            (p("customer", &["status", "status"], Purpose::Aggregate), "customer.status is read twice"),
            (p("customer", &[], Purpose::Aggregate), "customer reads no column"),
        ];
        for (projection, problem) in cases {
            assert_eq!(projection.problems(), [problem]);
        }
        assert_eq!(p("customer", &["status"], Purpose::Brief).problems(), Vec::<String>::new());
        assert_eq!(p("policy", &["commission"], Purpose::Aggregate).problems(), Vec::<String>::new());
    }

    #[test]
    fn the_query_reads_only_live_rows_of_the_named_columns() {
        assert_eq!(
            CUSTOMERS.sql(),
            "SELECT \"county_fips\", \"birth_date\", \"status\" FROM \"customer\" WHERE deleted_at IS NULL"
        );
        assert!(!CMS_PLANS.sql().contains("WHERE"));
        let db = memory();
        db.execute_batch(
            "INSERT INTO customer (id, name, county_fips, birth_date, status, version, created_at, updated_at)
                 VALUES ('c1', 'Synthetic One', '39049', '1958-03-01', 'client', 1, 0, 0);
             INSERT INTO customer (id, name, status, version, created_at, updated_at, deleted_at)
                 VALUES ('c2', 'Synthetic Two', 'lead', 1, 0, 0, 5);",
        )
        .unwrap();
        let rows = CUSTOMERS.read(&db).unwrap();
        let text = |v: &str| Value::Text(v.to_owned());
        assert_eq!(rows, [vec![text("39049"), text("1958-03-01"), text("client")]]);
    }

    #[test]
    fn a_refused_projection_reads_nothing() {
        let names = Projection { table: "customer", columns: &["name"], use_: Purpose::Aggregate };
        assert!(matches!(names.read(&memory()), Err(AppError::Invalid { field: "projection", .. })));
    }
}
