-- Every record table ends with the same five columns. `records::Batch` relies on them.
-- Dates are YYYY-MM-DD, times are HH:MM, instants are UTC seconds, money is integer cents.
CREATE TABLE change (
    id INTEGER PRIMARY KEY,
    batch TEXT NOT NULL, at INTEGER NOT NULL, label TEXT NOT NULL,
    tbl TEXT NOT NULL, row_id TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('create', 'update', 'trash', 'restore')),
    fields TEXT NOT NULL,
    before TEXT, after TEXT,
    undone INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX change_batch ON change (batch);
CREATE INDEX change_row ON change (tbl, row_id);

CREATE TABLE draft (key TEXT PRIMARY KEY, body TEXT NOT NULL, at INTEGER NOT NULL) STRICT;

CREATE TABLE plan_type (
    id TEXT PRIMARY KEY, name TEXT NOT NULL COLLATE NOCASE UNIQUE, description TEXT, active INTEGER NOT NULL DEFAULT 1,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE TABLE activity_type (
    id TEXT PRIMARY KEY, name TEXT NOT NULL COLLATE NOCASE UNIQUE, description TEXT, icon TEXT NOT NULL, color TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;

CREATE TABLE customer (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, email TEXT, phone TEXT, address TEXT, zip TEXT,
    county_fips TEXT, birth_date TEXT, current_coverage TEXT, notes TEXT, join_date TEXT,
    status TEXT NOT NULL DEFAULT 'lead' CHECK (status IN ('lead', 'prospect', 'client', 'inactive')),
    status_pinned INTEGER NOT NULL DEFAULT 0, was_client INTEGER NOT NULL DEFAULT 0, had_in_force INTEGER NOT NULL DEFAULT 0,
    do_not_contact INTEGER NOT NULL DEFAULT 0,
    permission TEXT NOT NULL DEFAULT 'unknown' CHECK (permission IN ('unknown', 'granted', 'denied', 'unverified')),
    permission_refused INTEGER NOT NULL DEFAULT 0,
    permission_date TEXT, permission_source TEXT, permission_channels TEXT NOT NULL DEFAULT '[]',
    review TEXT NOT NULL DEFAULT '[]',
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE INDEX customer_name ON customer (name COLLATE NOCASE) WHERE deleted_at IS NULL;
CREATE TABLE customer_interest (
    id TEXT PRIMARY KEY, customer_id TEXT NOT NULL REFERENCES customer ON DELETE CASCADE, plan_type_id TEXT NOT NULL REFERENCES plan_type,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE UNIQUE INDEX customer_interest_pair ON customer_interest (customer_id, plan_type_id) WHERE deleted_at IS NULL;
CREATE TABLE status_history (
    id TEXT PRIMARY KEY, customer_id TEXT NOT NULL REFERENCES customer ON DELETE CASCADE, old_status TEXT, new_status TEXT NOT NULL,
    entered_at INTEGER, reason TEXT, automatic INTEGER NOT NULL DEFAULT 0, policy_id TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE INDEX status_history_customer ON status_history (customer_id);
CREATE TABLE appointment_proof (
    id TEXT PRIMARY KEY, customer_id TEXT NOT NULL REFERENCES customer ON DELETE CASCADE, date TEXT, plan_type_ids TEXT NOT NULL DEFAULT '[]', document_id TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
-- Sealed to the field key. Never part of a change image, a list or a search.
CREATE TABLE protected (
    customer_id TEXT NOT NULL REFERENCES customer ON DELETE CASCADE, field TEXT NOT NULL CHECK (field IN ('ssn', 'medicare_id')),
    sealed BLOB NOT NULL, last4 TEXT NOT NULL, match_tag BLOB NOT NULL, PRIMARY KEY (customer_id, field)
) STRICT;

CREATE TABLE plan (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, plan_type_id TEXT NOT NULL REFERENCES plan_type, carrier TEXT NOT NULL, plan_year INTEGER,
    cms_contract TEXT, cms_plan TEXT, cms_segment TEXT, premium INTEGER, coverage TEXT, description TEXT, document_url TEXT,
    default_commission INTEGER, default_residual INTEGER, retired_on TEXT, retired_reason TEXT,
    review TEXT NOT NULL DEFAULT '[]',
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE TABLE cms_dataset (plan_year INTEGER PRIMARY KEY, source TEXT NOT NULL, release TEXT, imported_at INTEGER NOT NULL) STRICT;
CREATE TABLE cms_plan (
    plan_year INTEGER NOT NULL REFERENCES cms_dataset ON DELETE CASCADE, contract TEXT NOT NULL, plan TEXT NOT NULL, segment TEXT NOT NULL,
    name TEXT NOT NULL, carrier TEXT NOT NULL, kind TEXT NOT NULL, premium INTEGER, PRIMARY KEY (plan_year, contract, plan, segment)
) STRICT;
CREATE TABLE cms_area (
    plan_year INTEGER NOT NULL REFERENCES cms_dataset ON DELETE CASCADE, contract TEXT NOT NULL, plan TEXT NOT NULL, segment TEXT NOT NULL, county_fips TEXT NOT NULL,
    PRIMARY KEY (plan_year, contract, plan, segment, county_fips)
) STRICT, WITHOUT ROWID;

CREATE TABLE policy (
    id TEXT PRIMARY KEY, customer_id TEXT NOT NULL REFERENCES customer, plan_id TEXT REFERENCES plan,
    plan_name TEXT NOT NULL, plan_type TEXT NOT NULL, carrier TEXT NOT NULL, cms_id TEXT, plan_year INTEGER, snapshot_is_current INTEGER NOT NULL DEFAULT 0,
    sale_date TEXT, effective_date TEXT, end_date TEXT,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'active', 'cancelled', 'ended')),
    ever_active INTEGER NOT NULL DEFAULT 0, policy_number TEXT, commission INTEGER, notes TEXT, unmatched_reason TEXT,
    review TEXT NOT NULL DEFAULT '[]',
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE INDEX policy_customer ON policy (customer_id);
CREATE INDEX policy_plan ON policy (plan_id);
-- The residual for a month is the row with the latest from_month at or before it. '0000-00' is the original amount.
CREATE TABLE policy_residual (
    id TEXT PRIMARY KEY, policy_id TEXT NOT NULL REFERENCES policy ON DELETE CASCADE, from_month TEXT NOT NULL, amount INTEGER,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE UNIQUE INDEX policy_residual_month ON policy_residual (policy_id, from_month) WHERE deleted_at IS NULL;
CREATE TABLE policy_history (
    id TEXT PRIMARY KEY, policy_id TEXT NOT NULL REFERENCES policy ON DELETE CASCADE, old_status TEXT, new_status TEXT NOT NULL, effective_on TEXT, reason TEXT, recorded_at INTEGER NOT NULL,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;

CREATE TABLE event (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL CHECK (kind IN ('seminar', 'workshop', 'exhibition', 'meeting', 'other')),
    description TEXT, status TEXT NOT NULL DEFAULT 'planned' CHECK (status IN ('planned', 'in_progress', 'completed', 'cancelled')),
    date TEXT NOT NULL, start_time TEXT, end_time TEXT, location TEXT, capacity INTEGER, registration INTEGER NOT NULL DEFAULT 0,
    cost_marketing INTEGER NOT NULL DEFAULT 0, cost_booth INTEGER NOT NULL DEFAULT 0, cost_giveaway INTEGER NOT NULL DEFAULT 0, cost_other INTEGER NOT NULL DEFAULT 0, notes TEXT,
    review TEXT NOT NULL DEFAULT '[]',
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE TABLE event_attendee (
    id TEXT PRIMARY KEY, event_id TEXT NOT NULL REFERENCES event ON DELETE CASCADE, customer_id TEXT REFERENCES customer ON DELETE SET NULL,
    name TEXT NOT NULL, email TEXT, phone TEXT, role TEXT NOT NULL DEFAULT 'prospect' CHECK (role IN ('attendee', 'prospect', 'lead', 'client', 'referral', 'other')),
    registered INTEGER NOT NULL DEFAULT 1, registered_on TEXT, attended INTEGER, notes TEXT, source TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE UNIQUE INDEX event_attendee_customer ON event_attendee (event_id, customer_id) WHERE customer_id IS NOT NULL AND deleted_at IS NULL;
CREATE TABLE event_policy (
    id TEXT PRIMARY KEY, event_id TEXT NOT NULL REFERENCES event ON DELETE CASCADE, policy_id TEXT NOT NULL REFERENCES policy ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('direct', 'follow_up', 'referral')), is_primary INTEGER NOT NULL DEFAULT 0, source TEXT, notes TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE UNIQUE INDEX event_policy_pair ON event_policy (event_id, policy_id) WHERE deleted_at IS NULL;
CREATE UNIQUE INDEX event_policy_primary ON event_policy (policy_id) WHERE is_primary = 1 AND deleted_at IS NULL;
CREATE TABLE event_outcome (
    id TEXT PRIMARY KEY, event_id TEXT NOT NULL REFERENCES event ON DELETE CASCADE, attended INTEGER, prospects INTEGER, leads INTEGER, clients INTEGER, override_reason TEXT,
    rating INTEGER CHECK (rating BETWEEN 1 AND 5), notes TEXT, follow_up INTEGER NOT NULL DEFAULT 0, follow_up_notes TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;

CREATE TABLE activity (
    id TEXT PRIMARY KEY, type_id TEXT NOT NULL REFERENCES activity_type, date TEXT NOT NULL, time TEXT, notes TEXT NOT NULL DEFAULT '',
    customer_id TEXT REFERENCES customer ON DELETE SET NULL, event_id TEXT REFERENCES event ON DELETE SET NULL, policy_id TEXT REFERENCES policy ON DELETE SET NULL,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE INDEX activity_customer ON activity (customer_id);
CREATE INDEX activity_date ON activity (date);
CREATE TABLE task (
    id TEXT PRIMARY KEY, title TEXT NOT NULL, notes TEXT, due_date TEXT NOT NULL, due_time TEXT,
    priority TEXT NOT NULL DEFAULT 'medium' CHECK (priority IN ('low', 'medium', 'high')),
    purpose TEXT NOT NULL DEFAULT 'other' CHECK (purpose IN ('service', 'outreach', 'follow_up', 'other')),
    state TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'completed', 'cancelled')), completed_at INTEGER, is_follow_up INTEGER NOT NULL DEFAULT 0,
    customer_id TEXT REFERENCES customer ON DELETE SET NULL, event_id TEXT REFERENCES event ON DELETE SET NULL, policy_id TEXT REFERENCES policy ON DELETE SET NULL,
    source_kind TEXT, source_ref TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE INDEX task_due ON task (due_date) WHERE state = 'open' AND deleted_at IS NULL;
CREATE INDEX task_customer ON task (customer_id);
CREATE UNIQUE INDEX task_no_duplicate ON task (customer_id, source_kind, source_ref, purpose)
    WHERE state = 'open' AND deleted_at IS NULL AND source_ref IS NOT NULL AND customer_id IS NOT NULL;

CREATE TABLE folder (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT REFERENCES folder,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE TABLE document (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, category TEXT NOT NULL DEFAULT 'general', description TEXT, folder_id TEXT REFERENCES folder, current_version_id TEXT,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE TABLE document_version (
    id TEXT PRIMARY KEY, document_id TEXT NOT NULL REFERENCES document ON DELETE CASCADE, file TEXT NOT NULL UNIQUE, wrapped_key BLOB NOT NULL,
    size INTEGER NOT NULL, sha256 TEXT NOT NULL, mime TEXT NOT NULL, added_at INTEGER NOT NULL
) STRICT;
CREATE INDEX document_version_sha ON document_version (sha256);
CREATE TABLE document_link (
    id TEXT PRIMARY KEY, document_id TEXT NOT NULL REFERENCES document ON DELETE CASCADE, kind TEXT NOT NULL CHECK (kind IN ('customer', 'plan', 'policy', 'event', 'task', 'activity')), record_id TEXT NOT NULL,
    version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER, deleted_batch TEXT
) STRICT;
CREATE UNIQUE INDEX document_link_pair ON document_link (document_id, kind, record_id) WHERE deleted_at IS NULL;
CREATE INDEX document_link_record ON document_link (kind, record_id);

INSERT INTO plan_type (id, name, version, created_at, updated_at) VALUES
    ('pt-advantage', 'Medicare Advantage', 1, 0, 0), ('pt-supplement', 'Medicare Supplement', 1, 0, 0),
    ('pt-drug', 'Prescription Drug Plan', 1, 0, 0), ('pt-ltc', 'Long-Term Care', 1, 0, 0);
INSERT INTO activity_type (id, name, icon, color, version, created_at, updated_at) VALUES
    ('at-call', 'Call', 'phone', 'blue', 1, 0, 0), ('at-email', 'Email', 'mail', 'teal', 1, 0, 0), ('at-meeting', 'Meeting', 'users', 'mauve', 1, 0, 0),
    ('at-event', 'Event', 'calendar', 'yellow', 1, 0, 0), ('at-follow-up', 'Follow-up', 'repeat', 'pink', 1, 0, 0), ('at-consultation', 'Consultation', 'message', 'green', 1, 0, 0);
