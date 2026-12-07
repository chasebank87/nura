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
    /// App configuration and health for `app_status` and the app-state kinds (`tools.md` §9.1).
    Operational,
}

impl Purpose {
    fn allows(self, class: Egress) -> bool {
        match self {
            Purpose::Aggregate => matches!(class, Egress::Dimension | Egress::Measure),
            Purpose::Brief => class == Egress::Coarse,
            Purpose::Reference => class == Egress::Reference,
            Purpose::Operational => class == Egress::Operational,
        }
    }

    /// Whether ids and links may be read on the device for this use.
    fn joins(self) -> bool {
        matches!(self, Purpose::Aggregate | Purpose::Operational)
    }
}

/// One declared read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Projection {
    pub table: &'static str,
    pub columns: &'static [&'static str],
    pub use_: Purpose,
    /// `Local` columns read only on the device: record ids and links to join rows, and the few in
    /// `ON_DEVICE` that decide what a figure counts. Nothing in a result can hold them.
    pub local: &'static [&'static str],
}

/// `Local` columns a projection may read for use on the device only, apart from ids and links, with why.
pub const ON_DEVICE: &[(&str, &str, &str)] = &[
    ("customer", "review", "whether the record has review marks, for the count of records to review"),
    ("policy", "review", "whether an amount is unconfirmed, which makes it missing, as on the Book card"),
    ("plan", "review", "whether a plan's default amount is unconfirmed"),
    ("event", "review", "whether the record has review marks"),
    ("policy", "plan_year", "to find the policy's plan in the CMS data of that year"),
    ("policy_residual", "from_month", "the month an amount starts, to total residuals by month"),
    ("plan_type", "name", "to find the type of a policy that has no catalog plan"),
    ("task", "completed_at", "whether a task was completed on the snapshot's day"),
    ("task", "is_follow_up", "to count follow-ups"),
    ("event", "location", "to group events by venue under a `vn_` handle"),
    ("event_attendee", "registered", "to count who registered"),
    ("event_policy", "kind", "to count policies by how they came from an event"),
    ("event_policy", "is_primary", "to total commission from the event a policy counts for"),
    ("event_outcome", "created_at", "to find an event's newest outcome"),
    ("status_history", "created_at", "to put steps entered at the same time in order"),
    ("appointment_proof", "date", "a Scope of Appointment's state: valid, expiring, expired or undated"),
    ("cms_plan_detail", "plan_year", "to find a policy's plan in the CMS data of its year"),
    ("cms_plan_detail", "contract", "to find a policy's plan by its CMS id"),
    ("cms_plan_detail", "plan", "to find a policy's plan by its CMS id"),
    ("cms_plan_detail", "segment", "to find a policy's plan by its CMS id"),
    ("cms_plan_detail", "drugs", "whether a policy's plan covers drugs, which puts it in MA or MAPD"),
    ("task", "source_ref", "to group a batch's tasks under one `tg_` handle"),
    (
        "customer",
        "permission_refused",
        "an unverified refusal leaves a person out of every contact an action proposes",
    ),
    (
        "customer",
        "permission_date",
        "whether permission was given after a policy ended, before the plan calls a former member",
    ),
    (
        "customer",
        "permission_source",
        "whether call permission rests on a sign-in sheet or raffle slip, which isn't permission",
    ),
    ("customer", "created_at", "when a lead was added, for the plan's new-lead playbooks"),
    ("customer", "address", "whether a mailing address is on file, for the permission card"),
    ("appointment_proof", "plan_type_ids", "which plan categories a Scope of Appointment covers"),
    ("appointment_proof", "document_id", "whether a Scope of Appointment has its signed document"),
];

/// Whether a `Local` column may be read for use on the device: a record id, a link to one, or a column in
/// `ON_DEVICE`.
fn on_device(table: &str, column: &str) -> bool {
    column == "id" || column.ends_with("_id") || ON_DEVICE.iter().any(|(t, c, _)| (*t, *c) == (table, column))
}

/// Customers for book aggregates: where they live, their age band, their status and whether they may be
/// contacted.
pub const CUSTOMERS: Projection = Projection {
    table: "customer",
    columns: &[
        "county_fips",
        "birth_date",
        "status",
        "zip",
        "permission",
        "do_not_contact",
        "join_date",
        "was_client",
        "had_in_force",
        "permission_channels",
    ],
    use_: Purpose::Aggregate,
    local: &["id", "review"],
};

/// The plan types each customer is interested in, as categories.
pub const INTERESTS: Projection = Projection {
    table: "customer_interest",
    columns: &["plan_type_id"],
    use_: Purpose::Aggregate,
    local: &["customer_id"],
};

/// Policies for book aggregates: category, carrier, CMS plan, dates, status and commission.
pub const POLICIES: Projection = Projection {
    table: "policy",
    columns: &[
        "plan_type",
        "carrier",
        "cms_id",
        "sale_date",
        "effective_date",
        "end_date",
        "status",
        "ever_active",
        "commission",
    ],
    use_: Purpose::Aggregate,
    local: &["id", "customer_id", "plan_id", "plan_year", "review"],
};

/// Each policy's residual amounts by month.
pub const RESIDUALS: Projection = Projection {
    table: "policy_residual",
    columns: &["amount"],
    use_: Purpose::Aggregate,
    local: &["policy_id", "from_month"],
};

/// Catalog plans' default amounts, year and retirement month. Names and CMS ids stay.
pub const PLANS: Projection = Projection {
    table: "plan",
    columns: &["default_commission", "default_residual", "plan_year", "retired_on"],
    use_: Purpose::Aggregate,
    local: &["id", "plan_type_id", "review"],
};

/// Plan types' stand-in amounts and whether they are in use.
pub const PLAN_TYPES: Projection = Projection {
    table: "plan_type",
    columns: &["stand_in_commission", "stand_in_residual", "active"],
    use_: Purpose::Aggregate,
    local: &["id", "name"],
};

/// Activity types: whether each is in use. Names, icons and colours stay.
pub const ACTIVITY_TYPES: Projection =
    Projection { table: "activity_type", columns: &["active"], use_: Purpose::Aggregate, local: &["id"] };

/// Events: kind, status, month and costs.
pub const EVENTS: Projection = Projection {
    table: "event",
    columns: &[
        "kind",
        "status",
        "date",
        "cost_marketing",
        "cost_booth",
        "cost_giveaway",
        "cost_other",
        "capacity",
    ],
    use_: Purpose::Aggregate,
    local: &["id", "location", "review"],
};

/// Who came to each event and in what role.
pub const ATTENDEES: Projection = Projection {
    table: "event_attendee",
    columns: &["role", "attended"],
    use_: Purpose::Aggregate,
    local: &["id", "event_id", "customer_id", "registered"],
};

/// The counts the agent typed in for an event.
pub const OUTCOMES: Projection = Projection {
    table: "event_outcome",
    columns: &["attended", "prospects", "leads", "clients", "rating"],
    use_: Purpose::Aggregate,
    local: &["event_id", "created_at"],
};

/// Which policies came from which event.
pub const EVENT_POLICIES: Projection = Projection {
    table: "event_policy",
    columns: &[],
    use_: Purpose::Aggregate,
    local: &["event_id", "policy_id", "kind", "is_primary"],
};

/// Tasks: when they are due, what for and their state.
pub const TASKS: Projection = Projection {
    table: "task",
    columns: &["due_date", "priority", "purpose", "state", "source_kind"],
    use_: Purpose::Aggregate,
    local: &["id", "customer_id", "event_id", "policy_id", "completed_at", "is_follow_up", "source_ref"],
};

/// Each customer's status steps, for the funnel.
pub const STATUS_STEPS: Projection = Projection {
    table: "status_history",
    columns: &["old_status", "new_status", "entered_at"],
    use_: Purpose::Aggregate,
    local: &["customer_id", "created_at"],
};

/// Activities: the day and type of each contact and who or what it was with.
pub const ACTIVITIES: Projection = Projection {
    table: "activity",
    columns: &["date", "type_id"],
    use_: Purpose::Aggregate,
    local: &["id", "customer_id", "policy_id", "event_id"],
};

/// Documents: the category only. Names, descriptions and files stay.
pub const DOCUMENTS: Projection = Projection {
    table: "document",
    columns: &["category"],
    use_: Purpose::Aggregate,
    local: &["id", "folder_id"],
};

/// What each document is linked to.
pub const DOCUMENT_LINKS: Projection = Projection {
    table: "document_link",
    columns: &["kind"],
    use_: Purpose::Aggregate,
    local: &["document_id", "record_id"],
};

/// The folder tree, by id only. Folder names stay.
pub const FOLDERS: Projection =
    Projection { table: "folder", columns: &[], use_: Purpose::Aggregate, local: &["id", "parent_id"] };

/// Each customer's Scopes of Appointment, for the digest. Only the date is read, on the device.
pub const PROOFS: Projection = Projection {
    table: "appointment_proof",
    columns: &[],
    use_: Purpose::Aggregate,
    local: &["customer_id", "date", "plan_type_ids", "document_id"],
};

/// One person's contact rules, read live when an action proposes contact and again on Confirm
/// (spec §11.1). Nothing it reads goes in a result: only who is in which group, as counts.
pub const CONTACTS: Projection = Projection {
    table: "customer",
    columns: &["status", "was_client", "do_not_contact", "permission", "permission_channels"],
    use_: Purpose::Aggregate,
    local: &["id", "permission_refused", "permission_date", "permission_source"],
};

/// What the sales plan's playbooks read about each customer beyond the book's copy, live and on the device
/// only (spec §7.5): when the record was added and whether a mailing address is on file. Snapshot copies
/// hold no free text, so this is never copied.
pub const PLAN_PEOPLE: Projection = Projection {
    table: "customer",
    columns: &[],
    use_: Purpose::Aggregate,
    local: &["id", "created_at", "address"],
};

/// What the book and record tools and the digest read, in each copy.
pub const BOOK: &[Projection] = &[
    CUSTOMERS,
    INTERESTS,
    POLICIES,
    RESIDUALS,
    PLANS,
    PLAN_TYPES,
    EVENTS,
    ATTENDEES,
    OUTCOMES,
    EVENT_POLICIES,
    TASKS,
    STATUS_STEPS,
    ACTIVITIES,
    PROOFS,
    ACTIVITY_TYPES,
    DOCUMENTS,
    DOCUMENT_LINKS,
    FOLDERS,
];

/// Public CMS plans.
pub const CMS_PLANS: Projection = Projection {
    table: "cms_plan",
    columns: &["plan_year", "contract", "plan", "segment", "name", "carrier", "kind", "premium"],
    use_: Purpose::Reference,
    local: &[],
};

/// Where each public CMS plan is sold.
pub const CMS_AREAS: Projection = Projection {
    table: "cms_area",
    columns: &["plan_year", "contract", "plan", "segment", "county_fips"],
    use_: Purpose::Reference,
    local: &[],
};

/// The CMS plan of each policy, for book aggregates: its special needs type as a dimension. The plan's
/// key and drug coverage are read on the device to find and place it. A read that joins a policy to its
/// CMS plan uses this, never `CMS_DETAILS`, whose `Reference` use of `snp_type` would let one person's
/// special needs type go out as a row.
pub const HELD_PLANS: Projection = Projection {
    table: "cms_plan_detail",
    columns: &["snp_type"],
    use_: Purpose::Aggregate,
    local: &["plan_year", "contract", "plan", "segment", "drugs"],
};

/// The plan type of each public CMS plan, without its special needs type. Reads beside the book use it.
pub const CMS_TYPES: Projection = Projection {
    table: "cms_plan_detail",
    columns: &["plan_year", "contract", "plan", "segment", "plan_type"],
    use_: Purpose::Reference,
    local: &[],
};

/// The plan type, special needs type and drug coverage of each public CMS plan. Only the CMS tools read
/// it; no file that reads the book may (a source test in `privacy.rs` checks).
pub const CMS_DETAILS: Projection = Projection {
    table: "cms_plan_detail",
    columns: &["plan_year", "contract", "plan", "segment", "plan_type", "snp_type", "drugs", "pbp"],
    use_: Purpose::Reference,
    local: &[],
};

/// The stored figures of each public CMS plan. The file and columns they came from stay out.
pub const CMS_FIGURES: Projection = Projection {
    table: "cms_figure",
    columns: &[
        "plan_year",
        "contract",
        "plan",
        "segment",
        "figure",
        "kind",
        "low",
        "high",
        "per",
        "days",
        "note",
    ],
    use_: Purpose::Reference,
    local: &[],
};

/// The loaded plan years. The file names and the import time stay out.
pub const CMS_DATASETS: Projection = Projection {
    table: "cms_dataset",
    columns: &["plan_year", "release", "origin", "pbp"],
    use_: Purpose::Reference,
    local: &[],
};

/// Every declared projection. A test checks each one against the egress map.
pub const ALL: &[Projection] = &[
    CUSTOMERS,
    CONTACTS,
    PLAN_PEOPLE,
    INTERESTS,
    ACTIVITY_TYPES,
    DOCUMENTS,
    DOCUMENT_LINKS,
    FOLDERS,
    POLICIES,
    RESIDUALS,
    PLANS,
    PLAN_TYPES,
    EVENTS,
    ATTENDEES,
    OUTCOMES,
    EVENT_POLICIES,
    TASKS,
    STATUS_STEPS,
    ACTIVITIES,
    PROOFS,
    CMS_PLANS,
    CMS_AREAS,
    CMS_DETAILS,
    HELD_PLANS,
    CMS_TYPES,
    CMS_FIGURES,
    CMS_DATASETS,
];

/// One equality test on a projected column, such as the plan year.
pub type Where = (&'static str, Value);

impl Projection {
    /// Why the egress map refuses this read. Empty when every column allows the use.
    pub fn problems(&self) -> Vec<String> {
        let mut out = vec![];
        if self.columns.is_empty() && self.local.is_empty() {
            out.push(format!("{} reads no column", self.table));
        }
        let all: Vec<&str> = self.columns.iter().chain(self.local).copied().collect();
        for (i, column) in all.iter().enumerate() {
            let name = format!("{}.{column}", self.table);
            let local = i >= self.columns.len();
            if all[..i].contains(column) {
                out.push(format!("{name} is read twice"));
            } else if !egress::reachable(self.table, column) {
                out.push(format!("{name} is out of reach"));
            } else if local
                && !(self.use_ == Purpose::Aggregate && on_device(self.table, column))
                && !(self.use_.joins() && (*column == "id" || column.ends_with("_id")))
            {
                out.push(format!("{name} can't be read on the device for {:?}", self.use_));
            } else if !local && !egress::uses(self.table, column).iter().any(|u| self.use_.allows(u.class)) {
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
        self.sql_where(&[]).unwrap_or_default()
    }

    /// The index of a column in each row this read gives: its columns, then its local columns.
    pub fn at(&self, column: &str) -> Option<usize> {
        self.columns.iter().chain(self.local).position(|c| *c == column)
    }

    /// The rows of this read, one value per column in order. A read the egress map refuses runs nothing.
    pub fn read(&self, db: &Connection) -> Result<Vec<Vec<Value>>> {
        self.read_where(db, &[])
    }

    /// The query for this read with an equality test on each named column. Every named column must be one
    /// the projection reads, so a test can't reach a column the egress map didn't allow.
    pub fn sql_where(&self, tests: &[&str]) -> Option<String> {
        if tests.iter().any(|c| !self.columns.contains(c) && !self.local.contains(c)) {
            return None;
        }
        let mut terms: Vec<String> =
            tests.iter().enumerate().map(|(i, c)| format!("\"{c}\" = ?{}", i + 1)).collect();
        if self.trashable() {
            terms.push("deleted_at IS NULL".to_owned());
        }
        let columns: Vec<String> =
            self.columns.iter().chain(self.local).map(|c| format!("\"{c}\"")).collect();
        let filter = if terms.is_empty() { String::new() } else { format!(" WHERE {}", terms.join(" AND ")) };
        Some(format!("SELECT {} FROM \"{}\"{filter}", columns.join(", "), self.table))
    }

    /// The distinct values of one projected column among the rows that pass the tests.
    pub fn distinct(&self, db: &Connection, column: &str, tests: &[Where]) -> Result<Vec<Value>> {
        let names: Vec<&str> = tests.iter().map(|(c, _)| *c).collect();
        let ok = self.problems().is_empty() && self.columns.contains(&column);
        let (true, Some(sql)) = (ok, self.sql_where(&names)) else {
            return invalid("projection", Reason::NotAllowed);
        };
        let sql = format!("SELECT DISTINCT \"{column}\" FROM ({sql})");
        let mut query = db.prepare_cached(&sql)?;
        let values = rusqlite::params_from_iter(tests.iter().map(|(_, v)| v));
        let rows = query.query_map(values, |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The rows whose columns equal the given values, one value per column in order.
    pub fn read_where(&self, db: &Connection, tests: &[Where]) -> Result<Vec<Vec<Value>>> {
        let names: Vec<&str> = tests.iter().map(|(c, _)| *c).collect();
        let (true, Some(sql)) = (self.problems().is_empty(), self.sql_where(&names)) else {
            return invalid("projection", Reason::NotAllowed);
        };
        let mut query = db.prepare_cached(&sql)?;
        let width = self.columns.len() + self.local.len();
        let values = rusqlite::params_from_iter(tests.iter().map(|(_, v)| v));
        let rows = query.query_map(values, |row| (0..width).map(|i| row.get(i)).collect())?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// A read of named settings. A setting is a row by name, so the egress map can't class its value by
/// column: only the keys in `egress::OPERATIONAL_SETTINGS` are Operational, and a read that names any other
/// key reads nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsRead {
    pub keys: &'static [&'static str],
}

/// The settings `app_status` reads for its appearance and security topics: the Operational list itself.
pub const APP_SETTINGS: SettingsRead = SettingsRead { keys: egress::OPERATIONAL_SETTINGS };

/// Every declared settings read. The walk checks each one.
pub const ALL_SETTINGS: &[SettingsRead] = &[APP_SETTINGS];

impl SettingsRead {
    /// Why the egress map refuses this read. Empty when every key is Operational.
    pub fn problems(&self) -> Vec<String> {
        let mut out = vec![];
        if self.keys.is_empty() {
            out.push("setting reads no key".to_owned());
        }
        for (i, key) in self.keys.iter().enumerate() {
            if self.keys[..i].contains(key) {
                out.push(format!("setting {key} is read twice"));
            } else if !egress::OPERATIONAL_SETTINGS.contains(key) {
                out.push(format!("setting {key} can't be read for Operational"));
            }
        }
        out
    }

    /// The stored value of each key that has one. A read the egress map refuses runs nothing.
    pub fn read(&self, db: &Connection) -> Result<std::collections::BTreeMap<String, String>> {
        if !self.problems().is_empty() {
            return invalid("projection", Reason::NotAllowed);
        }
        let marks: Vec<String> = (1..=self.keys.len()).map(|i| format!("?{i}")).collect();
        let sql =
            format!("SELECT \"name\", \"value\" FROM \"setting\" WHERE \"name\" IN ({})", marks.join(", "));
        let mut query = db.prepare_cached(&sql)?;
        let rows = query.query_map(rusqlite::params_from_iter(self.keys), |r| Ok((r.get(0)?, r.get(1)?)))?;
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
        let names =
            Projection { table: "customer", columns: &["name"], use_: Purpose::Aggregate, local: &[] };
        assert_eq!(check(&[names]), ["customer.name can't be read for Aggregate"]);
    }

    #[test]
    fn a_projection_is_refused_for_the_wrong_use_or_an_unreachable_column() {
        let p = |table, columns, use_| Projection { table, columns, use_, local: &[] };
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
    fn only_ids_links_and_listed_columns_are_read_on_the_device() {
        let p = |table, local, use_| Projection { table, columns: &[], use_, local };
        let cases = [
            (
                p("customer", &["notes"], Purpose::Aggregate),
                "customer.notes can't be read on the device for Aggregate",
            ),
            (
                p("customer", &["name"], Purpose::Aggregate),
                "customer.name can't be read on the device for Aggregate",
            ),
            (
                p("cms_plan", &["contract"], Purpose::Reference),
                "cms_plan.contract can't be read on the device for Reference",
            ),
            (p("customer", &["id"], Purpose::Brief), "customer.id can't be read on the device for Brief"),
            (p("protected", &["customer_id"], Purpose::Aggregate), "protected.customer_id is out of reach"),
        ];
        for (projection, problem) in cases {
            assert_eq!(projection.problems(), [problem]);
        }
        for (table, column, why) in ON_DEVICE {
            assert!(!why.is_empty());
            let local: &'static [&'static str] = Box::leak(Box::new([*column]));
            assert_eq!(
                p(table, local, Purpose::Aggregate).problems(),
                Vec::<String>::new(),
                "{table}.{column}"
            );
        }
        assert_eq!(p("task", &["customer_id"], Purpose::Aggregate).problems(), Vec::<String>::new());
        assert_eq!(POLICIES.at("customer_id"), Some(POLICIES.columns.len() + 1));
        assert_eq!(BOOK.iter().filter(|b| b.use_ == Purpose::Aggregate).count(), BOOK.len());
    }

    #[test]
    fn the_query_reads_only_live_rows_of_the_named_columns() {
        assert_eq!(
            CUSTOMERS.sql(),
            "SELECT \"county_fips\", \"birth_date\", \"status\", \"zip\", \"permission\", \"do_not_contact\", \
             \"join_date\", \"was_client\", \"had_in_force\", \"permission_channels\", \"id\", \"review\" FROM \"customer\" WHERE deleted_at IS NULL"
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
        assert_eq!(
            rows,
            [vec![
                text("39049"),
                text("1958-03-01"),
                text("client"),
                Value::Null,
                text("unknown"),
                Value::Integer(0),
                Value::Null,
                Value::Integer(0),
                Value::Integer(0),
                text("[]"),
                text("c1"),
                text("[]")
            ]]
        );
    }

    #[test]
    fn a_filtered_read_tests_only_projected_columns() {
        assert_eq!(
            CMS_AREAS.sql_where(&["plan_year", "county_fips"]).unwrap(),
            "SELECT \"plan_year\", \"contract\", \"plan\", \"segment\", \"county_fips\" FROM \"cms_area\" \
             WHERE \"plan_year\" = ?1 AND \"county_fips\" = ?2"
        );
        assert_eq!(
            CUSTOMERS.sql_where(&["status"]).unwrap(),
            "SELECT \"county_fips\", \"birth_date\", \"status\", \"zip\", \"permission\", \"do_not_contact\", \
             \"join_date\", \"was_client\", \"had_in_force\", \"permission_channels\", \"id\", \"review\" FROM \"customer\" WHERE \"status\" = ?1 AND deleted_at IS NULL"
        );
        assert_eq!(CMS_DATASETS.sql_where(&["source"]), None);
        assert!(CMS_DATASETS.distinct(&memory(), "files", &[]).is_err());
        let db = memory();
        let tests = [("source", Value::Text("x".into()))];
        assert!(matches!(CMS_DATASETS.read_where(&db, &tests), Err(AppError::Invalid { .. })));
        assert_eq!(
            CMS_AREAS.read_where(&db, &[("plan_year", Value::Integer(2027))]).unwrap(),
            Vec::<Vec<Value>>::new()
        );
    }

    #[test]
    fn snp_type_goes_out_as_rows_only_from_the_cms_tools_projection() {
        let reads: Vec<(&str, Purpose)> = ALL
            .iter()
            .filter(|p| p.columns.contains(&"snp_type") || p.local.contains(&"snp_type"))
            .map(|p| (p.table, p.use_))
            .collect();
        assert_eq!(reads, [("cms_plan_detail", Purpose::Reference), ("cms_plan_detail", Purpose::Aggregate)]);
        assert_eq!(CMS_DETAILS.use_, Purpose::Reference);
        assert_eq!(HELD_PLANS.use_, Purpose::Aggregate);
        assert!(!CMS_TYPES.columns.contains(&"snp_type"));
        assert_eq!(HELD_PLANS.problems(), Vec::<String>::new());
        // Read for rows beside a policy, the key and drug columns are refused on the device.
        let joined = Projection { use_: Purpose::Reference, ..HELD_PLANS };
        assert_eq!(joined.problems().len(), HELD_PLANS.local.len());
    }

    #[test]
    fn the_walk_fails_on_a_change_image_a_parked_record_or_a_setting_off_the_list() {
        let p = |table, columns, use_| Projection { table, columns, use_, local: &[] };
        let cases = [
            (p("change", &["before"], Purpose::Operational), "change.before is out of reach"),
            (p("change", &["after"], Purpose::Aggregate), "change.after is out of reach"),
            (p("sync_parked", &["record"], Purpose::Operational), "sync_parked.record is out of reach"),
            (p("sync_unknown", &["kept"], Purpose::Operational), "sync_unknown.kept is out of reach"),
            (p("change", &["label"], Purpose::Operational), "change.label can't be read for Operational"),
            (p("setting", &["value"], Purpose::Operational), "setting.value can't be read for Operational"),
            (p("change", &["tbl"], Purpose::Aggregate), "change.tbl can't be read for Aggregate"),
            (p("sync_tombstone", &["tbl"], Purpose::Operational), "sync_tombstone.tbl is out of reach"),
        ];
        for (projection, problem) in cases {
            assert_eq!(projection.problems(), [problem]);
        }
        let changes = Projection {
            table: "change",
            columns: &["tbl", "action", "at", "undone"],
            use_: Purpose::Operational,
            local: &["id"],
        };
        assert_eq!(changes.problems(), Vec::<String>::new());
        let names = Projection { local: &["label"], ..changes };
        assert_eq!(names.problems(), ["change.label can't be read on the device for Operational"]);

        assert_eq!(
            ALL_SETTINGS.iter().flat_map(SettingsRead::problems).collect::<Vec<_>>(),
            Vec::<String>::new()
        );
        let log = SettingsRead { keys: &["theme", "backup.log"] };
        assert_eq!(log.problems(), ["setting backup.log can't be read for Operational"]);
        assert_eq!(SettingsRead { keys: &["ai.budget"] }.problems().len(), 1);
        let db = memory();
        crate::records::settings::set(&db, "backup.log", "[]").unwrap();
        crate::records::settings::set(&db, "theme", "dusk").unwrap();
        assert!(matches!(log.read(&db), Err(AppError::Invalid { field: "projection", .. })));
        let read = SettingsRead { keys: &["theme", "motion"] }.read(&db).unwrap();
        assert_eq!(read.into_iter().collect::<Vec<_>>(), [("theme".to_owned(), "dusk".to_owned())]);
    }

    #[test]
    fn a_refused_projection_reads_nothing() {
        let names =
            Projection { table: "customer", columns: &["name"], use_: Purpose::Aggregate, local: &[] };
        assert!(matches!(names.read(&memory()), Err(AppError::Invalid { field: "projection", .. })));
    }
}
