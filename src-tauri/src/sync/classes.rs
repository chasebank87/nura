//! What syncs: the sync class of every table and column, as listed in the spec's "Sync class for each
//! table". A test checks this list against the real schema, so a new table or column needs a decision here.

/// How one column is treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Sent to other devices and merged per field.
    Sync,
    /// Stays on this device.
    Device,
    /// Each device works it out itself. It syncs only while `customer.status_pinned` is set.
    Derived,
}

/// How a row is named in `sync_row.row_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// One text column, such as `id`, or `name` for settings.
    Column(&'static str),
    /// Two columns joined with a slash, for `protected (customer_id, field)`.
    Pair(&'static str, &'static str),
}

/// Which rows of a table sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rows {
    All,
    /// Rows are written once and never changed. Removal still leaves a stamp.
    InsertOnly,
    /// Only rows whose key is listed. A name that ends in `*` covers every key with that start.
    Keys(&'static [&'static str]),
}

#[derive(Debug)]
pub struct Table {
    pub name: &'static str,
    pub key: Key,
    pub rows: Rows,
    /// Every column apart from the key, with its class.
    pub columns: &'static [(&'static str, Class)],
}

use Class::{Derived, Device, Sync};

/// Columns that every record table ends with. `version` counts edits on this device only.
macro_rules! record {
    ($name:literal, [$($column:literal),* $(,)?]) => {
        record!($name, [$(($column, Sync)),*], [])
    };
    ($name:literal, [$(($column:literal, $class:expr)),* $(,)?], []) => {
        Table {
            name: $name,
            key: Key::Column("id"),
            rows: Rows::All,
            columns: &[
                $(($column, $class),)*
                ("version", Device),
                ("created_at", Sync),
                ("updated_at", Sync),
                ("deleted_at", Sync),
                ("deleted_batch", Sync),
            ],
        }
    };
}

pub const SYNCED: &[Table] = &[
    record!("plan_type", ["name", "description", "active", "stand_in_commission", "stand_in_residual"]),
    record!("activity_type", ["name", "description", "icon", "color", "active"]),
    record!(
        "customer",
        [
            ("name", Sync),
            ("email", Sync),
            ("phone", Sync),
            ("address", Sync),
            ("zip", Sync),
            ("county_fips", Sync),
            ("birth_date", Sync),
            ("current_coverage", Sync),
            ("notes", Sync),
            ("join_date", Sync),
            ("status", Derived),
            ("status_pinned", Sync),
            ("was_client", Derived),
            ("had_in_force", Derived),
            ("do_not_contact", Sync),
            ("permission", Sync),
            ("permission_refused", Sync),
            ("permission_date", Sync),
            ("permission_source", Sync),
            ("permission_channels", Sync),
            ("review", Sync),
            ("first_name", Sync),
            ("last_name", Sync),
            ("member_id", Sync),
        ],
        []
    ),
    record!("customer_interest", ["customer_id", "plan_type_id"]),
    record!(
        "status_history",
        ["customer_id", "old_status", "new_status", "entered_at", "reason", "automatic", "policy_id"]
    ),
    record!(
        "consent_history",
        [
            "customer_id",
            "permission",
            "refused",
            "channels",
            "date",
            "source",
            "do_not_contact",
            "entered_at"
        ]
    ),
    record!("appointment_proof", ["customer_id", "date", "plan_type_ids", "document_id"]),
    record!(
        "plan",
        [
            "name",
            "plan_type_id",
            "carrier",
            "plan_year",
            "cms_contract",
            "cms_plan",
            "cms_segment",
            "premium",
            "coverage",
            "description",
            "document_url",
            "default_commission",
            "default_residual",
            "retired_on",
            "retired_reason",
            "review",
        ]
    ),
    record!(
        "policy",
        [
            "customer_id",
            "plan_id",
            "plan_name",
            "plan_type",
            "carrier",
            "cms_id",
            "plan_year",
            "snapshot_is_current",
            "sale_date",
            "effective_date",
            "end_date",
            "status",
            "ever_active",
            "policy_number",
            "commission",
            "notes",
            "unmatched_reason",
            "review",
            "allowance",
            "allowance_on",
        ]
    ),
    record!("policy_residual", ["policy_id", "from_month", "amount"]),
    record!(
        "policy_history",
        ["policy_id", "old_status", "new_status", "effective_on", "reason", "recorded_at"]
    ),
    record!(
        "event",
        [
            "name",
            "kind",
            "description",
            "status",
            "date",
            "start_time",
            "end_time",
            "location",
            "capacity",
            "registration",
            "cost_marketing",
            "cost_booth",
            "cost_giveaway",
            "cost_other",
            "notes",
            "review",
        ]
    ),
    record!(
        "event_attendee",
        [
            "event_id",
            "customer_id",
            "name",
            "email",
            "phone",
            "role",
            "registered",
            "registered_on",
            "attended",
            "notes",
            "source",
        ]
    ),
    record!("event_policy", ["event_id", "policy_id", "kind", "is_primary", "source", "notes"]),
    record!(
        "event_outcome",
        [
            "event_id",
            "attended",
            "prospects",
            "leads",
            "clients",
            "override_reason",
            "rating",
            "notes",
            "follow_up",
            "follow_up_notes",
        ]
    ),
    record!("activity", ["type_id", "date", "time", "notes", "customer_id", "event_id", "policy_id"]),
    record!(
        "task",
        [
            "title",
            "notes",
            "due_date",
            "due_time",
            "priority",
            "purpose",
            "state",
            "completed_at",
            "is_follow_up",
            "customer_id",
            "event_id",
            "policy_id",
            "source_kind",
            "source_ref",
        ]
    ),
    record!("folder", ["name", "parent_id"]),
    record!("document", ["name", "category", "description", "folder_id", "current_version_id"]),
    record!("document_link", ["document_id", "kind", "record_id"]),
    // The assistant's conversations, read the same on every device (Nura assistant spec, "Storage and sync
    // classes"). Messages are never edited; a trigger refuses it. Handles hold record ids, never values.
    record!(
        "ai_conversation",
        ["title", "pinned", "has_person", "public_only", "snapshot_id", "week_cut", "day_cut", "watermark"]
    ),
    record!("ai_message", ["conversation_id", "role", "parts", "cost"]),
    record!(
        "ai_handle",
        [
            "conversation_id",
            "handle",
            "kind",
            "origin",
            "records",
            "figure",
            "lineage",
            "member_kind",
            "sort",
            "withheld",
            "person_scoped",
            "scope",
            "spec",
            "former",
        ]
    ),
    record!("ai_chart", ["handle_id", "figures", "as_of"]),
    record!("ai_release", ["conversation_id", "digest_week", "cell_key", "value"]),
    record!("ai_insight", ["title", "body", "refs", "charts"]),
    record!("ai_digest", ["week", "findings", "narration", "narrated_by"]),
    record!("ai_tpmo_count", ["county_fips", "organizations", "plans", "represents_all"]),
    // The sales plan's state per ISO week. No person ids: each device rebuilds the rows from the playbooks.
    record!("ai_plan", ["week", "snapshot_id", "state", "applied_batch"]),
    // Plan comparison cards, display only. Each goes to Trash with its conversation.
    record!(
        "ai_comparison",
        ["handle", "conversation_id", "customer_id", "county_fips", "year", "criteria", "ranked", "reasons"]
    ),
    // The sealed value and its match tag. They stay sealed to the field key inside the record.
    Table {
        name: "protected",
        key: Key::Pair("customer_id", "field"),
        rows: Rows::All,
        columns: &[("sealed", Sync), ("last4", Sync), ("match_tag", Sync)],
    },
    // The file itself goes to the blob zone.
    Table {
        name: "document_version",
        key: Key::Column("id"),
        rows: Rows::InsertOnly,
        columns: &[
            ("document_id", Sync),
            ("file", Sync),
            ("wrapped_key", Sync),
            ("size", Sync),
            ("sha256", Sync),
            ("mime", Sync),
            ("added_at", Sync),
        ],
    },
    // `idle_minutes` and the CMS download setting stay per device (owner decision 5). The assistant's
    // listed keys hold one value for the whole vault; its other `ai.*` keys stay on each device.
    Table {
        name: "setting",
        key: Key::Column("name"),
        rows: Rows::Keys(&[
            "theme",
            "show_nura",
            "celebrations",
            "motion",
            "cards",
            "reminders",
            "ai.retention",
            "ai.narrator_device",
            "ai.insights",
            "ai.release_config",
            "ai.release_record",
            "ai.commission",
            "ai.plan",
            "ai.plan_daily_cap",
            "ai.plan_days",
            "ai.playbook.*",
            "agent.name",
            "agent.phone",
            "agent.email",
            "agent.website",
        ]),
        columns: &[("value", Sync)],
    },
    // Pins and saved views sync (owner decision 5). Form drafts and the last view stay.
    Table {
        name: "draft",
        key: Key::Column("key"),
        rows: Rows::Keys(&["pins:v1", "views:*"]),
        columns: &[("body", Sync), ("at", Device)],
    },
];

/// Tables that never sync. Each needs a reason in the spec.
pub const DEVICE_ONLY: &[&str] = &[
    // Undo state and the change log.
    "change",
    "protected_undo",
    "allowance_undo",
    // Rebuilt on each device by download or import.
    "cms_dataset",
    "cms_plan",
    "cms_area",
    "cms_plan_detail",
    "cms_figure",
    // One scan session per vault.
    "scan",
    "scan_page",
    "scan_line",
    "scan_group",
    "scan_layout",
    "scan_record",
    "scan_seen",
    // Sync's own state.
    "sync_row",
    "sync_meta",
    "sync_parked",
    "sync_skew",
    "sync_tombstone",
    "sync_notice",
    "sync_redirect",
    "sync_out",
    "sync_keyring",
    "sync_device",
    "sync_blob",
    "sync_restore",
    "sync_restore_seen",
    "sync_unknown",
    // What left this device, its own spend, its copies of the projections, and the Mac's MCP pairings.
    "ai_egress",
    "ai_usage",
    "ai_snapshot",
    "ai_mcp_client",
];

/// The clock that a column's changes go under. The two trash columns form one register.
pub fn register(column: &str) -> &str {
    match column {
        "deleted_at" | "deleted_batch" => "trash",
        other => other,
    }
}

/// The clock name for a row removed for good.
pub const PURGED: &str = "_purged";

pub fn table(name: &str) -> Option<&'static Table> {
    SYNCED.iter().find(|t| t.name == name)
}

impl Table {
    /// Whether a row with this key syncs.
    pub fn syncs_key(&self, key: &str) -> bool {
        match self.rows {
            Rows::All | Rows::InsertOnly => true,
            Rows::Keys(keys) => keys.iter().any(|k| match k.strip_suffix('*') {
                Some(start) => key.starts_with(start),
                None => key == *k,
            }),
        }
    }

    pub fn class(&self, column: &str) -> Option<Class> {
        self.columns.iter().find(|(c, _)| *c == column).map(|(_, class)| *class)
    }

    pub fn key_columns(&self) -> Vec<&'static str> {
        match self.key {
            Key::Column(c) => vec![c],
            Key::Pair(a, b) => vec![a, b],
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::vault::db::memory;

    #[test]
    fn every_table_and_column_has_a_class() {
        let db = memory();
        let tables: BTreeSet<String> = db
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite!_%' ESCAPE '!'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let listed: BTreeSet<String> =
            SYNCED.iter().map(|t| t.name).chain(DEVICE_ONLY.iter().copied()).map(str::to_owned).collect();
        assert_eq!(tables, listed, "a table without a sync class");
        for table in SYNCED {
            let actual: BTreeSet<String> = db
                .prepare("SELECT name FROM pragma_table_info(?1)")
                .unwrap()
                .query_map([table.name], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            let classed: BTreeSet<String> = table
                .key_columns()
                .into_iter()
                .chain(table.columns.iter().map(|(c, _)| *c))
                .map(str::to_owned)
                .collect();
            assert_eq!(actual, classed, "{} has a column without a sync class", table.name);
        }
    }

    #[test]
    fn the_record_tables_are_the_undoable_ones_and_derived_columns_are_on_customer_only() {
        for name in crate::records::TABLES {
            assert_eq!(table(name).map(|t| t.key), Some(Key::Column("id")), "{name}");
        }
        for table in SYNCED {
            let derived = table.columns.iter().filter(|(_, c)| *c == Derived).count();
            assert_eq!(derived, if table.name == "customer" { 3 } else { 0 }, "{}", table.name);
        }
    }

    #[test]
    fn listed_keys_and_starts_select_rows() {
        let setting = table("setting").unwrap();
        assert!(setting.syncs_key("theme") && !setting.syncs_key("idle_minutes"));
        assert!(!setting.syncs_key("cms_download") && !setting.syncs_key("passphrase_confirmed"));
        let draft = table("draft").unwrap();
        assert!(draft.syncs_key("pins:v1") && draft.syncs_key("views:customers"));
        assert!(
            !draft.syncs_key("view:last") && !draft.syncs_key("recent:v1") && !draft.syncs_key("pins:v2")
        );
        assert!(table("customer").unwrap().syncs_key("anything"));
    }

    #[test]
    fn the_assistants_vault_wide_settings_sync_and_its_device_switches_stay() {
        let setting = table("setting").unwrap();
        for key in [
            "ai.retention",
            "ai.narrator_device",
            "ai.insights",
            "ai.release_config",
            "ai.release_record",
            "ai.commission",
            "ai.plan",
            "ai.plan_daily_cap",
            "ai.plan_days",
            "ai.playbook.welcome",
            "ai.playbook.turning_65",
            "agent.name",
            "agent.phone",
            "agent.email",
            "agent.website",
        ] {
            assert!(setting.syncs_key(key), "{key}");
        }
        for key in [
            "ai.enabled",
            "ai.model",
            "ai.checklist",
            "ai.budget",
            "ai.news",
            "ai.web_research",
            "ai.mcp_enabled",
        ] {
            assert!(!setting.syncs_key(key), "{key}");
        }
        for name in ["ai_egress", "ai_usage", "ai_snapshot", "ai_mcp_client"] {
            assert!(DEVICE_ONLY.contains(&name) && table(name).is_none(), "{name}");
        }
        assert_eq!(table("ai_message").map(|t| t.rows), Some(Rows::All), "trashing a message syncs");
    }
}
