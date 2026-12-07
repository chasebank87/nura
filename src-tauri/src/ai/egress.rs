//! What each vault column may become when it leaves the device, as listed in the spec's "Egress classes".
//! A test checks this map against the real schema, so a new table or column needs a decision here. A column
//! the map doesn't name is `Local`, so a new field can't leak by accident.

/// Where a value may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Egress {
    /// Public data that isn't about the agent's customers. May go as rows.
    Reference,
    /// May be a group-by key or filter in a released aggregate. Never a value on one person's row.
    Dimension,
    /// May be counted or summed in a released aggregate.
    Measure,
    /// May appear on one person's description, coarsened to a fixed bucket.
    Coarse,
    /// App configuration and health that describe the vault, not a customer.
    Operational,
    /// Never leaves the device in any form.
    Local,
}

/// The shape a value takes for one use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// The stored value as it is: a closed enum, a flag, a count or a public value.
    Value,
    /// A date cut to its year and month.
    Month,
    /// The first three digits of a ZIP. `000` when the area is small.
    Zip3,
    /// An age band from a birth date. The date and the exact age stay.
    AgeBand,
    /// A plan type mapped to its category. Only in aggregates.
    Category,
    /// A plan type's category on one person's description. LTC goes as `other`, since it hints at health.
    PersonCategory,
    /// A carrier name matched to a CMS organization, otherwise "Other carrier". Only in aggregates.
    Carrier,
    /// A carrier on one person's description, as `Carrier`. A carrier that sells only SNP plans goes as
    /// "Other carrier", since it hints at Medicaid or a chronic condition.
    PersonCarrier,
    /// A public CMS contract and plan id. Only in aggregates.
    CmsPlan,
    /// The CMS special needs type joined to a policy. Only in aggregates, and never beside an age band.
    SnpType,
    /// An event's capacity as a band, never the number.
    CapacityBand,
    /// A scope of appointment's state on a date.
    ProofState,
    /// The agent's own money, as totals only. The synced setting `ai.commission` turns it off.
    Money,
    /// How long ago an instant was, as an Age bucket: `within_hour | today | 1_7d | 8_30d | over_30d |
    /// never | clock_ahead` (`tools.md` §9.1). The instant stays.
    Age,
}

/// The synced setting that turns off every `Money` use.
pub const COMMISSION: &str = "ai.commission";

/// Forms that can't share one breakdown. A SNP type beside an age band could point at one person.
pub const NEVER_TOGETHER: &[(Form, Form)] = &[(Form::SnpType, Form::AgeBand)];

impl Form {
    /// The closed set of values this form can take, when it has one.
    pub fn values(self) -> Option<&'static [&'static str]> {
        match self {
            Form::AgeBand => Some(&["under_65", "65_69", "70_74", "75_79", "80_84", "85_89", "90_plus"]),
            Form::Category => Some(&["ma", "mapd", "pdp", "supplement", "ltc", "other"]),
            Form::PersonCategory => Some(&["ma", "mapd", "pdp", "supplement", "other"]),
            Form::CapacityBand => Some(&["under_11", "11_25", "26_50", "over_50", "none"]),
            Form::ProofState => Some(&["valid", "expiring_30_days", "expired", "date_unknown", "none"]),
            Form::Age => Some(&["within_hour", "today", "1_7d", "8_30d", "over_30d", "never", "clock_ahead"]),
            _ => None,
        }
    }

    /// The setting that turns this use off.
    pub fn turned_off_by(self) -> Option<&'static str> {
        (self == Form::Money).then_some(COMMISSION)
    }

    /// Whether two forms may be dimensions of one breakdown. `NEVER_TOGETHER` lists the pairs that can't.
    pub fn can_share_breakdown(self, other: Form) -> bool {
        !NEVER_TOGETHER.iter().any(|&(a, b)| (a, b) == (self, other) || (b, a) == (self, other))
    }
}

/// One way a column's value may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Use {
    pub class: Egress,
    pub form: Form,
}

const fn to(class: Egress, form: Form) -> Use {
    Use { class, form }
}

use Egress::{Coarse, Dimension, Local, Measure, Operational, Reference};

/// Which columns a table names, and what the rest are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Projections may read it. Every column is named.
    Named,
    /// No projection may read it. Every column is `Local`.
    Unreachable,
}

#[derive(Debug)]
pub struct Table {
    pub name: &'static str,
    pub scope: Scope,
    pub columns: &'static [(&'static str, &'static [Use])],
}

pub const LOCAL: &[Use] = &[to(Local, Form::Value)];
const REFERENCE: &[Use] = &[to(Reference, Form::Value)];
const DIMENSION: &[Use] = &[to(Dimension, Form::Value)];
const DIMENSION_COARSE: &[Use] = &[to(Dimension, Form::Value), to(Coarse, Form::Value)];
const DIMENSION_MEASURE: &[Use] = &[to(Dimension, Form::Value), to(Measure, Form::Value)];
const MONTH: &[Use] = &[to(Dimension, Form::Month)];
const MONTH_MEASURE: &[Use] = &[to(Dimension, Form::Month), to(Measure, Form::Month)];
const COUNT: &[Use] = &[to(Measure, Form::Value)];
const MONEY: &[Use] = &[to(Measure, Form::Money)];
const CATEGORY: &[Use] = &[to(Dimension, Form::Category)];
const CATEGORY_COARSE: &[Use] = &[to(Dimension, Form::Category), to(Coarse, Form::PersonCategory)];
/// App state a status function reads: a closed enum, a flag, a table name or a bounded config value.
const OPERATIONAL: &[Use] = &[to(Operational, Form::Value)];
/// An instant a status function reads, which goes only as an Age bucket.
const AGE: &[Use] = &[to(Operational, Form::Age)];

/// `customer.county_fips`. Counsel's answer to Q1, or the restricted release config, may make it `LOCAL`.
pub const COUNTY_FIPS: &[Use] = DIMENSION;

/// Columns of a projectable table that stay out of every projection and wire type.
/// The raw rows of the change log and of sync stay out too: a change's images and a record in transit hold
/// any field of any record (`tools.md` §4.2).
pub const EXCLUDED: &[(&str, &str)] = &[
    ("policy", "allowance"),
    ("policy", "allowance_on"),
    ("change", "before"),
    ("change", "after"),
    ("sync_parked", "record"),
    ("sync_unknown", "kept"),
];

/// Settings whose value is Operational: what `app_status` reads through `project::SettingsRead`
/// (`tools.md` §9.2). Every other setting's value is `Local`, and a read that names one fails the walk.
pub const OPERATIONAL_SETTINGS: &[&str] = &[
    "theme",
    "show_nura",
    "celebrations",
    "motion",
    "cards",
    "idle_minutes",
    "lock_grace",
    "passphrase_confirmed",
    "backup.schedule",
];

/// Columns that every record table ends with, after its id. Record ids and `version` stay `Local`.
macro_rules! record {
    ($name:literal, local [$($column:literal),* $(,)?]) => {
        record!($name, [$(($column, LOCAL)),*])
    };
    ($name:literal, [$(($column:literal, $uses:expr)),* $(,)?]) => {
        Table {
            name: $name,
            scope: Scope::Named,
            columns: &[
                ("id", LOCAL),
                $(($column, $uses),)*
                ("version", LOCAL),
                ("created_at", LOCAL),
                ("updated_at", LOCAL),
                ("deleted_at", LOCAL),
                ("deleted_batch", LOCAL),
            ],
        }
    };
}

/// A public table. Every column is named, so a new one is `Local` until someone decides.
macro_rules! reference {
    ($name:literal, [$($column:literal),* $(,)?]) => {
        Table { name: $name, scope: Scope::Named, columns: &[$(($column, REFERENCE)),*] }
    };
    ($name:literal, [$(($column:literal, $uses:expr)),* $(,)?]) => {
        Table { name: $name, scope: Scope::Named, columns: &[$(($column, $uses)),*] }
    };
}

const fn unreachable(name: &'static str) -> Table {
    Table { name, scope: Scope::Unreachable, columns: &[] }
}

pub const TABLES: &[Table] = &[
    record!(
        "plan_type",
        [
            ("name", LOCAL),
            ("description", LOCAL),
            ("active", DIMENSION_COARSE),
            ("stand_in_commission", MONEY),
            ("stand_in_residual", MONEY),
        ]
    ),
    record!(
        "activity_type",
        [
            ("name", LOCAL),
            ("description", LOCAL),
            ("icon", LOCAL),
            ("color", LOCAL),
            ("active", DIMENSION_COARSE)
        ]
    ),
    record!(
        "customer",
        [
            ("name", LOCAL),
            ("email", LOCAL),
            ("phone", LOCAL),
            ("address", LOCAL),
            ("zip", &[to(Local, Form::Value), to(Dimension, Form::Zip3)]),
            ("county_fips", COUNTY_FIPS),
            ("birth_date", &[to(Local, Form::Value), to(Dimension, Form::AgeBand)]),
            ("current_coverage", LOCAL),
            ("notes", LOCAL),
            ("join_date", MONTH),
            ("status", DIMENSION_COARSE),
            ("status_pinned", LOCAL),
            ("was_client", DIMENSION),
            ("had_in_force", DIMENSION),
            ("do_not_contact", DIMENSION_COARSE),
            ("permission", DIMENSION_COARSE),
            ("permission_refused", LOCAL),
            ("permission_date", LOCAL),
            ("permission_source", LOCAL),
            ("permission_channels", DIMENSION_COARSE),
            ("review", LOCAL),
            ("first_name", LOCAL),
            ("last_name", LOCAL),
            ("member_id", LOCAL),
        ]
    ),
    record!("customer_interest", [("customer_id", LOCAL), ("plan_type_id", CATEGORY)]),
    // The funnel counts who entered each status and when, as months. The reason stays.
    record!(
        "status_history",
        [
            ("customer_id", LOCAL),
            ("old_status", DIMENSION),
            ("new_status", DIMENSION),
            ("entered_at", MONTH_MEASURE),
            ("reason", LOCAL),
            ("automatic", LOCAL),
            ("policy_id", LOCAL),
        ]
    ),
    record!(
        "consent_history",
        local ["customer_id", "permission", "refused", "channels", "date", "source", "do_not_contact", "entered_at"]
    ),
    record!(
        "appointment_proof",
        [
            ("customer_id", LOCAL),
            ("date", &[to(Coarse, Form::ProofState)]),
            ("plan_type_ids", &[to(Coarse, Form::PersonCategory)]),
            ("document_id", LOCAL),
        ]
    ),
    record!(
        "plan",
        [
            ("name", LOCAL),
            ("plan_type_id", LOCAL),
            ("carrier", LOCAL),
            ("plan_year", DIMENSION_COARSE),
            ("cms_contract", LOCAL),
            ("cms_plan", LOCAL),
            ("cms_segment", LOCAL),
            ("premium", LOCAL),
            ("coverage", LOCAL),
            ("description", LOCAL),
            ("document_url", LOCAL),
            ("default_commission", MONEY),
            ("default_residual", MONEY),
            ("retired_on", MONTH),
            ("retired_reason", LOCAL),
            ("review", LOCAL),
        ]
    ),
    record!(
        "policy",
        [
            ("customer_id", LOCAL),
            ("plan_id", LOCAL),
            ("plan_name", LOCAL),
            ("plan_type", CATEGORY_COARSE),
            ("carrier", &[to(Dimension, Form::Carrier), to(Coarse, Form::PersonCarrier)]),
            ("cms_id", &[to(Local, Form::Value), to(Dimension, Form::CmsPlan)]),
            ("plan_year", LOCAL),
            ("snapshot_is_current", LOCAL),
            ("sale_date", MONTH),
            ("effective_date", MONTH),
            ("end_date", MONTH),
            ("status", DIMENSION_COARSE),
            ("ever_active", DIMENSION_COARSE),
            ("policy_number", LOCAL),
            ("commission", MONEY),
            ("notes", LOCAL),
            ("unmatched_reason", LOCAL),
            ("review", LOCAL),
            ("allowance", LOCAL),
            ("allowance_on", LOCAL),
        ]
    ),
    record!("policy_residual", [("policy_id", LOCAL), ("from_month", LOCAL), ("amount", MONEY)]),
    record!(
        "policy_history",
        local ["policy_id", "old_status", "new_status", "effective_on", "reason", "recorded_at"]
    ),
    record!(
        "event",
        [
            ("name", LOCAL),
            ("kind", DIMENSION),
            ("description", LOCAL),
            ("status", DIMENSION),
            ("date", MONTH),
            ("start_time", LOCAL),
            ("end_time", LOCAL),
            ("location", LOCAL),
            ("capacity", &[to(Dimension, Form::CapacityBand)]),
            ("registration", LOCAL),
            ("cost_marketing", MONEY),
            ("cost_booth", MONEY),
            ("cost_giveaway", MONEY),
            ("cost_other", MONEY),
            ("notes", LOCAL),
            ("review", LOCAL),
        ]
    ),
    // Attendees may not be customers. Only who came and in what role is counted.
    record!(
        "event_attendee",
        [
            ("event_id", LOCAL),
            ("customer_id", LOCAL),
            ("name", LOCAL),
            ("email", LOCAL),
            ("phone", LOCAL),
            ("role", COUNT),
            ("registered", LOCAL),
            ("registered_on", LOCAL),
            ("attended", COUNT),
            ("notes", LOCAL),
            ("source", LOCAL),
        ]
    ),
    record!("event_policy", local ["event_id", "policy_id", "kind", "is_primary", "source", "notes"]),
    record!(
        "event_outcome",
        [
            ("event_id", LOCAL),
            ("attended", COUNT),
            ("prospects", COUNT),
            ("leads", COUNT),
            ("clients", COUNT),
            ("override_reason", LOCAL),
            ("rating", DIMENSION_MEASURE),
            ("notes", LOCAL),
            ("follow_up", LOCAL),
            ("follow_up_notes", LOCAL),
        ]
    ),
    record!(
        "activity",
        [
            ("type_id", DIMENSION_MEASURE),
            ("date", MONTH_MEASURE),
            ("time", LOCAL),
            ("notes", LOCAL),
            ("customer_id", LOCAL),
            ("event_id", LOCAL),
            ("policy_id", LOCAL),
        ]
    ),
    record!(
        "task",
        [
            ("title", LOCAL),
            ("notes", LOCAL),
            ("due_date", MONTH_MEASURE),
            ("due_time", LOCAL),
            ("priority", DIMENSION_MEASURE),
            ("purpose", DIMENSION_MEASURE),
            ("state", DIMENSION_MEASURE),
            ("completed_at", LOCAL),
            ("is_follow_up", LOCAL),
            ("customer_id", LOCAL),
            ("event_id", LOCAL),
            ("policy_id", LOCAL),
            ("source_kind", DIMENSION_COARSE),
            ("source_ref", LOCAL),
        ]
    ),
    record!("document_link", [("document_id", LOCAL), ("kind", DIMENSION_COARSE), ("record_id", LOCAL)]),
    // A document's category maps onto a closed set; its name, description and files stay.
    record!(
        "document",
        [
            ("name", LOCAL),
            ("category", DIMENSION_COARSE),
            ("description", LOCAL),
            ("folder_id", LOCAL),
            ("current_version_id", LOCAL),
        ]
    ),
    // Folders are named after clients, so only the tree's shape is read.
    record!("folder", [("name", LOCAL), ("parent_id", LOCAL)]),
    // Public plan data. When and from which files the agent imported it stays.
    reference!(
        "cms_dataset",
        [
            ("plan_year", REFERENCE),
            ("source", LOCAL),
            ("release", REFERENCE),
            ("imported_at", LOCAL),
            ("origin", REFERENCE),
            ("files", LOCAL),
            ("pbp", REFERENCE)
        ]
    ),
    reference!(
        "cms_plan",
        ["plan_year", "contract", "plan", "segment", "name", "carrier", "kind", "premium"]
    ),
    reference!("cms_area", ["plan_year", "contract", "plan", "segment", "county_fips"]),
    // Joined to a policy, the SNP type says something about the person, so it counts only in aggregates.
    reference!(
        "cms_plan_detail",
        [
            ("plan_year", REFERENCE),
            ("contract", REFERENCE),
            ("plan", REFERENCE),
            ("segment", REFERENCE),
            ("plan_type", REFERENCE),
            ("snp_type", &[to(Reference, Form::Value), to(Local, Form::Value), to(Dimension, Form::SnpType)]),
            ("parent", REFERENCE),
            ("drugs", REFERENCE),
            ("pbp", REFERENCE),
        ]
    ),
    reference!(
        "cms_figure",
        [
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
            "source_file",
            "source_columns",
        ]
    ),
    // Sealed IDs, files, scans, drafts, undo state and the rest of sync's own state.
    unreachable("protected"),
    unreachable("protected_undo"),
    unreachable("allowance_undo"),
    unreachable("document_version"),
    unreachable("draft"),
    // Settings are rows by name. The name is Operational; a value only for a key in `OPERATIONAL_SETTINGS`.
    Table { name: "setting", scope: Scope::Named, columns: &[("name", OPERATIONAL), ("value", LOCAL)] },
    // The change log: what kind of record changed, how and when. Labels, ids, fields and the images stay.
    Table {
        name: "change",
        scope: Scope::Named,
        columns: &[
            ("id", LOCAL),
            ("batch", LOCAL),
            ("at", AGE),
            ("label", LOCAL),
            ("tbl", OPERATIONAL),
            ("row_id", LOCAL),
            ("action", OPERATIONAL),
            ("fields", LOCAL),
            ("before", LOCAL),
            ("after", LOCAL),
            ("undone", OPERATIONAL),
        ],
    },
    unreachable("scan"),
    unreachable("scan_page"),
    unreachable("scan_line"),
    unreachable("scan_group"),
    unreachable("scan_layout"),
    unreachable("scan_record"),
    unreachable("scan_seen"),
    // Sync's own state, as `sync::commands::status` reads it: which tables wait or were repaired, why and
    // when. Row ids, clocks, labels and the records in transit stay.
    Table {
        name: "sync_row",
        scope: Scope::Named,
        columns: &[
            ("tbl", OPERATIONAL),
            ("row_id", LOCAL),
            ("dirty", OPERATIONAL),
            ("clocks", LOCAL),
            ("last_batch", LOCAL),
            ("last_label", LOCAL),
        ],
    },
    Table {
        name: "sync_meta",
        scope: Scope::Named,
        columns: &[("id", LOCAL), ("device_id", LOCAL), ("hlc_last", LOCAL), ("enabled", OPERATIONAL)],
    },
    Table {
        name: "sync_parked",
        scope: Scope::Named,
        columns: &[
            ("id", LOCAL),
            ("tbl", OPERATIONAL),
            ("row_id", LOCAL),
            // A closed `ahead | waiting`, but every `reason` column is Local: the status function reads it.
            ("reason", LOCAL),
            ("ahead_ms", OPERATIONAL),
            ("record", LOCAL),
            ("at", AGE),
        ],
    },
    Table {
        name: "sync_skew",
        scope: Scope::Named,
        columns: &[("id", LOCAL), ("ahead_ms", OPERATIONAL), ("at", AGE)],
    },
    unreachable("sync_tombstone"),
    Table {
        name: "sync_notice",
        scope: Scope::Named,
        columns: &[
            ("id", LOCAL),
            ("kind", OPERATIONAL),
            ("tbl", OPERATIONAL),
            ("row_id", LOCAL),
            ("other", LOCAL),
            ("at", AGE),
        ],
    },
    unreachable("sync_redirect"),
    unreachable("sync_out"),
    unreachable("sync_keyring"),
    unreachable("sync_device"),
    unreachable("sync_blob"),
    Table {
        name: "sync_restore",
        scope: Scope::Named,
        columns: &[
            ("id", LOCAL),
            ("swap", OPERATIONAL),
            ("batch", LOCAL),
            ("label", LOCAL),
            ("at", AGE),
            ("kept", OPERATIONAL),
            ("restamped", LOCAL),
            ("done", OPERATIONAL),
            ("shown", LOCAL),
        ],
    },
    unreachable("sync_restore_seen"),
    Table {
        name: "sync_unknown",
        scope: Scope::Named,
        columns: &[("tbl", OPERATIONAL), ("row_id", LOCAL), ("kept", LOCAL)],
    },
    // The assistant's own state. What it holds already went out once, or never goes.
    unreachable("ai_conversation"),
    unreachable("ai_message"),
    unreachable("ai_handle"),
    unreachable("ai_chart"),
    unreachable("ai_release"),
    unreachable("ai_insight"),
    unreachable("ai_digest"),
    unreachable("ai_tpmo_count"),
    unreachable("ai_plan"),
    unreachable("ai_comparison"),
    unreachable("ai_egress"),
    unreachable("ai_usage"),
    unreachable("ai_snapshot"),
    unreachable("ai_mcp_client"),
];

/// The tables of the public market cache (spec §5.4), a separate file outside the vault. Everything in it is
/// public: feed items, the news quarantine's summaries of them, CMS's published files and the fetch state of
/// public addresses. Every column is `Reference`.
pub const CACHE_TABLES: &[(&str, &[&str])] = &[
    ("feed", &["feed", "release", "checked", "succeeded", "failures", "failing_since"]),
    ("fetched", &["address", "etag", "modified"]),
    (
        "news_item",
        &[
            "url",
            "source",
            "kind",
            "title",
            "published",
            "summary",
            "effective",
            "comments_close",
            "states",
            "counties",
            "carriers",
            "contracts",
        ],
    ),
    ("news_summary", &["url", "outcome", "summary", "topics", "states", "counties", "carriers", "at"]),
    (
        "cms_market_enrollment",
        &["month", "state", "county_fips", "contract", "organization", "parent", "plan_type", "enrolled"],
    ),
    (
        "cms_market_penetration",
        &["month", "state", "county_fips", "county_name", "eligibles", "enrolled", "penetration"],
    ),
    ("star_measure", &["year", "contract", "measure", "name", "stars", "note"]),
    ("star_low_performing", &["year", "contract"]),
    ("star_year", &["year", "low_listed"]),
    (
        "plan_crosswalk",
        &[
            "year",
            "previous_contract",
            "previous_plan",
            "previous_segment",
            "current_contract",
            "current_plan",
            "current_segment",
            "status",
        ],
    ),
];

/// The class of a public cache column: `Reference` for each listed one. The cache has nothing else.
pub fn cache_uses(table: &str, column: &str) -> Option<&'static [Use]> {
    CACHE_TABLES.iter().find(|(t, _)| *t == table).filter(|(_, c)| c.contains(&column)).map(|_| REFERENCE)
}

pub fn table(name: &str) -> Option<&'static Table> {
    TABLES.iter().find(|t| t.name == name)
}

/// Every use a column allows. A table or column the map doesn't know is `Local`.
pub fn uses(table: &str, column: &str) -> &'static [Use] {
    let Some(t) = self::table(table) else { return LOCAL };
    match t.columns.iter().find(|(c, _)| *c == column) {
        Some((_, uses)) => uses,
        None => LOCAL,
    }
}

/// Whether a projection may read the column at all.
pub fn reachable(table: &str, column: &str) -> bool {
    self::table(table).is_some_and(|t| t.scope != Scope::Unreachable) && !EXCLUDED.contains(&(table, column))
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::{
        ai::project::schema::{add_column, add_table, columns, tables},
        vault::db::memory,
    };

    /// Each table or column of the schema the map doesn't class, and each one the map names that the
    /// schema doesn't have.
    fn unclassed(db: &Connection) -> Vec<String> {
        let tables = tables(db);
        let mut out = vec![];
        for name in &tables {
            let Some(t) = table(name) else {
                out.push(format!("{name} has no egress class"));
                continue;
            };
            let actual = columns(db, name);
            if t.scope == Scope::Named {
                for column in actual.iter().filter(|c| !t.columns.iter().any(|(n, _)| n == c)) {
                    out.push(format!("{name}.{column} has no egress class"));
                }
            }
            for (column, _) in t.columns.iter().filter(|(c, _)| !actual.contains(*c)) {
                out.push(format!("{name}.{column} is not in the schema"));
            }
        }
        for t in TABLES.iter().filter(|t| !tables.contains(t.name)) {
            out.push(format!("{} is not in the schema", t.name));
        }
        out
    }

    #[test]
    fn every_table_and_column_has_a_class() {
        assert_eq!(unclassed(&memory()), Vec::<String>::new());
    }

    /// Each cache table or column that isn't classed `Reference`, and each listed one the cache lacks.
    fn unclassed_cache(db: &Connection) -> Vec<String> {
        let mut out = vec![];
        let found = tables(db);
        for name in &found {
            for column in columns(db, name) {
                if cache_uses(name, &column) != Some(REFERENCE) {
                    out.push(format!("{name}.{column} is not Reference"));
                }
            }
        }
        for (name, listed) in CACHE_TABLES {
            if !found.contains(*name) {
                out.push(format!("{name} is not in the cache"));
            }
            let actual = columns(db, name);
            out.extend(
                listed
                    .iter()
                    .filter(|c| !actual.contains(**c))
                    .map(|c| format!("{name}.{c} is not in the cache")),
            );
        }
        out
    }

    #[test]
    fn every_public_cache_table_is_reference_and_none_is_in_the_vault() {
        let cache = crate::records::market::Cache::memory().unwrap();
        assert_eq!(unclassed_cache(cache.connection()), Vec::<String>::new());
        add_column(cache.connection(), "news_item", "body");
        assert_eq!(unclassed_cache(cache.connection()), ["news_item.body is not Reference"]);
        let vault = tables(&memory());
        for (name, _) in CACHE_TABLES {
            assert!(!vault.contains(*name), "{name} is a vault table too");
        }
    }

    #[test]
    fn the_walk_reports_a_new_column_or_table() {
        let db = memory();
        add_column(&db, "customer", "shoe_size");
        add_column(&db, "protected", "hint");
        add_table(&db, "ai_scratch");
        // A column on an unreachable table is Local by the table's class, so only the other two show.
        assert_eq!(
            unclassed(&db),
            ["ai_scratch has no egress class", "customer.shoe_size has no egress class"]
        );
        assert_eq!(uses("customer", "shoe_size"), LOCAL);
        assert_eq!(uses("ai_scratch", "id"), LOCAL);
    }

    fn only_local(table: &str, column: &str) {
        assert_eq!(uses(table, column), LOCAL, "{table}.{column}");
    }

    #[test]
    fn identifiers_and_free_text_are_local_only() {
        for column in [
            "name",
            "first_name",
            "last_name",
            "phone",
            "email",
            "address",
            "member_id",
            "notes",
            "current_coverage",
            "permission_source",
        ] {
            only_local("customer", column);
        }
        for (table, column) in [
            ("policy", "policy_number"),
            ("policy", "plan_name"),
            ("plan", "name"),
            ("event", "name"),
            ("task", "title"),
            ("activity", "notes"),
            ("customer", "id"),
            ("policy", "version"),
        ] {
            only_local(table, column);
        }
    }

    #[test]
    fn every_free_text_column_is_local_wherever_it_appears() {
        let free = [
            "notes",
            "reason",
            "source",
            "description",
            "title",
            "location",
            "unmatched_reason",
            "coverage",
            "retired_reason",
            "document_url",
        ];
        let db = memory();
        let mut seen = 0;
        for t in TABLES {
            for column in columns(&db, t.name) {
                if free.contains(&column.as_str()) {
                    only_local(t.name, &column);
                    seen += 1;
                }
            }
        }
        assert!(seen > 20, "{seen}");
    }

    #[test]
    fn the_county_goes_through_one_constant() {
        assert_eq!(uses("customer", "county_fips"), COUNTY_FIPS);
        assert_eq!(COUNTY_FIPS, &[to(Dimension, Form::Value)]);
    }

    #[test]
    fn the_capacity_goes_only_as_a_band() {
        let uses = uses("event", "capacity");
        assert_eq!(uses, &[to(Dimension, Form::CapacityBand)]);
        assert!(uses.iter().all(|u| u.form != Form::Value));
        assert_eq!(Form::CapacityBand.values().unwrap(), ["under_11", "11_25", "26_50", "over_50", "none"]);
    }

    #[test]
    fn the_operational_columns_are_the_ones_the_status_functions_read() {
        let db = memory();
        let mut operational = vec![];
        for t in TABLES {
            for column in columns(&db, t.name) {
                if uses(t.name, &column).iter().any(|u| u.class == Egress::Operational) {
                    operational.push(format!("{}.{column}", t.name));
                }
            }
        }
        operational.sort();
        assert_eq!(
            operational,
            [
                "change.action",
                "change.at",
                "change.tbl",
                "change.undone",
                "setting.name",
                "sync_meta.enabled",
                "sync_notice.at",
                "sync_notice.kind",
                "sync_notice.tbl",
                "sync_parked.ahead_ms",
                "sync_parked.at",
                "sync_parked.tbl",
                "sync_restore.at",
                "sync_restore.done",
                "sync_restore.kept",
                "sync_restore.swap",
                "sync_row.dirty",
                "sync_row.tbl",
                "sync_skew.ahead_ms",
                "sync_skew.at",
                "sync_unknown.tbl",
            ]
        );
        // Every instant goes as an Age bucket, never as a time.
        for (table, column) in [("change", "at"), ("sync_parked", "at"), ("sync_notice", "at")] {
            assert_eq!(uses(table, column), AGE, "{table}.{column}");
        }
        assert_eq!(Form::Age.values().unwrap().len(), 7);
    }

    #[test]
    fn unreachable_groups_and_the_allowance_stay_out_of_projections() {
        let db = memory();
        let tables = tables(&db);
        let groups = ["protected", "document_version", "scan", "draft", "sync_", "ai_"];
        let mut seen = 0;
        for name in tables.iter().filter(|n| groups.iter().any(|g| n.starts_with(g))) {
            if table(name).is_some_and(|t| t.scope == Scope::Named) {
                continue;
            }
            for column in columns(&db, name) {
                assert!(!reachable(name, &column), "{name}.{column}");
                assert_eq!(uses(name, &column), LOCAL, "{name}.{column}");
            }
            seen += 1;
        }
        // Every unreachable table is in one of the groups, apart from `allowance_undo` below.
        assert_eq!(seen, TABLES.iter().filter(|t| t.scope == Scope::Unreachable).count() - 1);
        for column in ["last4", "match_tag", "sealed"] {
            assert!(!reachable("protected", column));
        }
        for (table, column) in
            [("policy", "allowance"), ("policy", "allowance_on"), ("allowance_undo", "before")]
        {
            assert!(!reachable(table, column), "{table}.{column}");
            only_local(table, column);
        }
        assert!(reachable("customer", "status") && reachable("policy", "plan_type"));
        // Links, a document's category and the folder tree are reachable for counting; names stay.
        assert!(reachable("document_link", "kind") && reachable("document", "category"));
        for (table, column) in [("document", "name"), ("document", "description"), ("folder", "name")] {
            only_local(table, column);
        }
    }

    #[test]
    fn the_raw_rows_of_the_change_log_sync_and_settings_stay_unreachable() {
        // The `change.*`, `sync_*`, `setting.*` row of spec §4.2 is split: the images, the records in transit
        // and every setting's value stay Local, and the images and records can't be read at all.
        for (table, column) in
            [("change", "before"), ("change", "after"), ("sync_parked", "record"), ("sync_unknown", "kept")]
        {
            assert!(!reachable(table, column), "{table}.{column}");
            only_local(table, column);
        }
        for (table, column) in [
            ("change", "label"),
            ("change", "fields"),
            ("change", "row_id"),
            ("sync_notice", "row_id"),
            ("sync_notice", "other"),
            ("sync_row", "clocks"),
            ("setting", "value"),
        ] {
            only_local(table, column);
        }
        for key in OPERATIONAL_SETTINGS {
            assert!(!key.starts_with("backup.log") && !key.starts_with("backup.folder"), "{key}");
            assert!(!key.starts_with("ai.") && !key.starts_with("agent."), "{key}");
        }
    }

    #[test]
    fn money_is_a_measure_that_the_commission_switch_turns_off() {
        for (table, column) in [
            ("policy", "commission"),
            ("policy_residual", "amount"),
            ("plan", "default_commission"),
            ("plan", "default_residual"),
            ("plan_type", "stand_in_commission"),
            ("plan_type", "stand_in_residual"),
            ("event", "cost_marketing"),
            ("event", "cost_booth"),
            ("event", "cost_giveaway"),
            ("event", "cost_other"),
        ] {
            assert_eq!(uses(table, column), MONEY, "{table}.{column}");
        }
        assert_eq!(Form::Money.turned_off_by(), Some(COMMISSION));
        assert_eq!(Form::Value.turned_off_by(), None);
    }

    #[test]
    fn one_persons_description_never_names_ltc_or_an_snp_only_carrier() {
        let db = memory();
        let mut coarse = 0;
        for t in TABLES {
            for column in columns(&db, t.name) {
                for u in uses(t.name, &column).iter().filter(|u| u.class == Coarse) {
                    assert!(
                        ![
                            Form::Category,
                            Form::Carrier,
                            Form::SnpType,
                            Form::CmsPlan,
                            Form::AgeBand,
                            Form::Month
                        ]
                        .contains(&u.form),
                        "{}.{column} is Coarse as {:?}",
                        t.name,
                        u.form
                    );
                    assert!(!u.form.values().unwrap_or_default().contains(&"ltc"), "{}.{column}", t.name);
                    coarse += 1;
                }
            }
        }
        assert!(coarse > 5, "{coarse}");
    }

    #[test]
    fn the_snp_type_never_shares_a_breakdown_with_an_age_band() {
        assert!(!Form::SnpType.can_share_breakdown(Form::AgeBand));
        assert!(!Form::AgeBand.can_share_breakdown(Form::SnpType));
        assert!(Form::SnpType.can_share_breakdown(Form::Value));
        assert!(Form::AgeBand.can_share_breakdown(Form::Category));
    }

    #[test]
    fn public_plan_data_is_reference() {
        for (table, column) in [
            ("cms_plan", "name"),
            ("cms_area", "county_fips"),
            ("cms_figure", "low"),
            ("cms_plan_detail", "plan_type"),
            ("cms_dataset", "release"),
        ] {
            assert_eq!(uses(table, column), REFERENCE, "{table}.{column}");
        }
        only_local("cms_dataset", "source");
        only_local("cms_dataset", "files");
        only_local("cms_dataset", "imported_at");
    }

    /// Every column the spec's field table names, with its uses. A review of the table and the code is
    /// one diff.
    #[test]
    fn the_field_table_in_the_spec() {
        use Form::*;
        let local = to(Local, Value);
        let dim = to(Dimension, Value);
        let coarse = to(Coarse, Value);
        let count = to(Measure, Value);
        let month = to(Dimension, Month);
        let money = to(Measure, Money);
        let cases: &[(&str, &str, &[Use])] = &[
            ("customer", "name", &[local]),
            ("customer", "first_name", &[local]),
            ("customer", "last_name", &[local]),
            ("customer", "phone", &[local]),
            ("customer", "email", &[local]),
            ("customer", "address", &[local]),
            ("customer", "zip", &[local, to(Dimension, Zip3)]),
            ("customer", "county_fips", &[dim]),
            ("customer", "birth_date", &[local, to(Dimension, AgeBand)]),
            ("customer", "member_id", &[local]),
            ("customer", "notes", &[local]),
            ("customer", "current_coverage", &[local]),
            ("customer", "permission_source", &[local]),
            ("customer", "status", &[dim, coarse]),
            ("customer", "was_client", &[dim]),
            ("customer", "had_in_force", &[dim]),
            ("customer", "join_date", &[month]),
            ("customer", "do_not_contact", &[dim, coarse]),
            ("customer", "permission", &[dim, coarse]),
            ("customer", "permission_channels", &[dim, coarse]),
            ("customer_interest", "plan_type_id", &[to(Dimension, Category)]),
            ("event_attendee", "role", &[count]),
            ("event_attendee", "attended", &[count]),
            ("event_attendee", "name", &[local]),
            ("event_attendee", "email", &[local]),
            ("event_attendee", "phone", &[local]),
            ("event_attendee", "customer_id", &[local]),
            ("event_attendee", "registered", &[local]),
            ("protected", "last4", &[local]),
            ("protected", "match_tag", &[local]),
            ("protected_undo", "before_last4", &[local]),
            ("policy", "allowance", &[local]),
            ("policy", "allowance_on", &[local]),
            ("allowance_undo", "after", &[local]),
            ("policy", "plan_type", &[to(Dimension, Category), to(Coarse, PersonCategory)]),
            ("cms_plan_detail", "snp_type", &[to(Reference, Value), local, to(Dimension, SnpType)]),
            ("policy", "cms_id", &[local, to(Dimension, CmsPlan)]),
            ("policy", "plan_name", &[local]),
            ("policy", "carrier", &[to(Dimension, Carrier), to(Coarse, PersonCarrier)]),
            ("policy", "sale_date", &[month]),
            ("policy", "effective_date", &[month]),
            ("policy", "end_date", &[month]),
            ("policy", "status", &[dim, coarse]),
            ("policy", "ever_active", &[dim, coarse]),
            ("policy", "policy_number", &[local]),
            ("policy", "commission", &[money]),
            ("policy_residual", "amount", &[money]),
            ("plan", "default_commission", &[money]),
            ("plan", "default_residual", &[money]),
            ("plan_type", "stand_in_commission", &[money]),
            ("plan_type", "stand_in_residual", &[money]),
            ("plan", "name", &[local]),
            ("event", "name", &[local]),
            ("event", "kind", &[dim]),
            ("event", "status", &[dim]),
            ("event", "date", &[month]),
            ("event", "capacity", &[to(Dimension, CapacityBand)]),
            ("event", "cost_marketing", &[money]),
            ("event_outcome", "attended", &[count]),
            ("event_outcome", "prospects", &[count]),
            ("event_outcome", "leads", &[count]),
            ("event_outcome", "clients", &[count]),
            ("event_outcome", "rating", &[dim, count]),
            ("activity", "type_id", &[dim, count]),
            ("activity", "date", &[month, to(Measure, Month)]),
            ("activity", "notes", &[local]),
            ("task", "purpose", &[dim, count]),
            ("task", "priority", &[dim, count]),
            ("task", "state", &[dim, count]),
            ("task", "due_date", &[month, to(Measure, Month)]),
            ("task", "title", &[local]),
            ("appointment_proof", "date", &[to(Coarse, ProofState)]),
            ("appointment_proof", "plan_type_ids", &[to(Coarse, PersonCategory)]),
            ("document", "name", &[local]),
            ("document_version", "file", &[local]),
            ("folder", "name", &[local]),
            ("scan_line", "state", &[local]),
            ("draft", "body", &[local]),
            ("change", "batch", &[local]),
            ("sync_row", "row_id", &[local]),
            ("setting", "value", &[local]),
            ("customer", "id", &[local]),
            ("customer", "version", &[local]),
            ("cms_plan", "name", &[to(Reference, Value)]),
        ];
        let db = memory();
        for (table, column, expected) in cases {
            let columns = columns(&db, table);
            assert!(columns.contains(*column), "{table}.{column} is not in the schema");
            assert_eq!(uses(table, column), *expected, "{table}.{column}");
        }
    }
}
