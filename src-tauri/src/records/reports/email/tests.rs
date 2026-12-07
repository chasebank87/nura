//! Emailing reports on a synthetic vault, with a fake compose window. Every name, number and address is
//! invented.

use std::{cell::RefCell, fs, os::unix::fs::PermissionsExt};

use serde_json::{Value, json};

use super::{super::tests::put, *};
use crate::{
    records::{Batch, assistant, reports::pdf::Block},
    row,
    vault::db::memory,
};

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()
}

/// A retiring plan with one customer and one in-force policy whose number is PN-SYNTH-0042.
fn retiring(db: &mut Connection) -> String {
    let plan = put(
        db,
        "plan",
        row! { "name" => "Synthetic Old Plan", "plan_type_id" => "pt-drug", "carrier" => "Example Health",
        "retired_on" => "2026-12-31", "retired_reason" => "Carrier left" },
    );
    let ann = put(
        db,
        "customer",
        row! { "name" => "Invented Quill", "phone" => "555-0107", "email" => "quill@example.com",
        "birth_date" => "1950-02-03", "notes" => "Invented note" },
    );
    put(
        db,
        "policy",
        row! { "customer_id" => ann, "plan_id" => plan.as_str(), "plan_name" => "Synthetic Old Plan",
        "plan_type" => "Prescription Drug Plan", "carrier" => "Example Health", "status" => "active",
        "ever_active" => 1, "effective_date" => "2026-01-01", "policy_number" => "PN-SYNTH-0042" },
    );
    plan
}

fn email(value: Value) -> Email {
    serde_json::from_value(value).unwrap()
}

fn retirement(plan: &str, clients: bool, fields: &[&str]) -> Email {
    email(json!({ "report": "plan_retirement", "plan": plan, "clients": clients, "fields": fields }))
}

fn overview(to_self: bool) -> Email {
    email(json!({ "report": "overview", "from": "2026-11-01", "to": "2026-11-30", "to_self": to_self }))
}

/// Every word the `Doc` holds, before rendering.
fn words(doc: &Doc) -> String {
    let mut out = vec![doc.title.clone()];
    out.extend(doc.lines.iter().cloned());
    for block in &doc.blocks {
        match block {
            Block::Heading { text } | Block::Text { text } => out.push(text.clone()),
            Block::Table { columns, rows, .. } => {
                out.extend(columns.iter().cloned());
                out.extend(rows.iter().flatten().cloned());
            }
        }
    }
    out.join("\n")
}

/// The compose window, as a test sees it: what it got, and whether the PDF was there when it opened.
struct Fake {
    seen: RefCell<Vec<(Mail, bool)>>,
    outcome: Outcome,
}

impl Fake {
    fn new(outcome: Outcome) -> Self {
        Fake { seen: RefCell::new(vec![]), outcome }
    }
}

impl Compose for Fake {
    fn open(&self, mail: &Mail) -> Outcome {
        let there = fs::read(&mail.path).is_ok_and(|b| b.starts_with(b"%PDF"));
        self.seen.borrow_mut().push((mail.clone(), there));
        self.outcome
    }
}

/// The files left in `email/`, at any depth.
fn left(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                walk(&entry.path(), out);
            } else {
                out.push(entry.path().display().to_string());
            }
        }
    }
    let mut out = vec![];
    walk(&root.join(FOLDER), &mut out);
    out
}

#[test]
fn the_default_retirement_attachment_has_no_client_table_and_no_policy_number() {
    let mut db = memory();
    let plan = retiring(&mut db);
    let doc = doc(&db, &retirement(&plan, false, &[])).unwrap();
    assert!(!doc.blocks.iter().any(|b| matches!(b, Block::Table { .. })), "{doc:?}");
    let text = words(&doc);
    for part in ["Synthetic Old Plan", "Retires 2026-12-31", "1 affected customer, 1 policy"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    for part in ["PN-SYNTH-0042", "Policy number", "Invented Quill", "555-0107"] {
        assert!(!text.contains(part), "{part} in {text}");
    }
    // A model's preselected fields don't turn the client list on.
    let preselected = retirement(&plan, false, &["phone", "email"]);
    assert!(!words(&self::doc(&db, &preselected).unwrap()).contains("555-0107"));
    let with = words(&self::doc(&db, &retirement(&plan, true, &[])).unwrap());
    assert!(with.contains("PN-SYNTH-0042") && with.contains("Invented Quill"), "{with}");
}

#[test]
fn golden_20_to_self_is_addressed_to_the_agent_only_when_their_address_is_set() {
    let db = memory();
    let fresh = dialog(&db, &overview(true)).unwrap();
    assert_eq!(fresh.line, "Opens Mail with overview.pdf attached. You choose who it goes to.");
    assert_eq!(recipient(&db, &overview(true)).unwrap(), None, "the To field stays empty");
    settings::set(&db, AGENT_EMAIL, "  agent@example.com ").unwrap();
    let to_me = dialog(&db, &overview(true)).unwrap();
    assert_eq!(to_me.line, "Opens Mail with overview.pdf addressed to you.");
    assert_eq!(to_me.copies, "Mail keeps its own copy in Drafts and Sent.");
    assert_eq!(recipient(&db, &overview(true)).unwrap().as_deref(), Some("agent@example.com"));
    let anyone = dialog(&db, &overview(false)).unwrap();
    assert_eq!(anyone.line, "Opens Mail with overview.pdf attached. You choose who it goes to.");
    assert_eq!(recipient(&db, &overview(false)).unwrap(), None);
    assert!(!to_me.retirement && to_me.columns.is_empty() && to_me.policy_note.is_none());
}

#[test]
fn include_client_list_previews_the_columns_and_shows_the_consent_rule() {
    let mut db = memory();
    let plan = retiring(&mut db);
    let off = dialog(&db, &retirement(&plan, false, &["phone"])).unwrap();
    assert!(off.retirement && off.columns.is_empty() && off.policy_note.is_none());
    let on = dialog(&db, &retirement(&plan, true, &["birth_date", "phone"])).unwrap();
    assert_eq!(
        on.columns,
        ["Policy", "Status", "Effective", "Last day", "Policy number", "Phone", "Birth date"]
    );
    assert_eq!(
        on.policy_note,
        Some(
            "The PDF includes policy numbers. Sharing a client's details with another agent, an FMO or another \
             TPMO needs that client's prior express written consent for that recipient (42 CFR \
             422.2274(g)(4))."
        )
    );
    assert!(dialog(&db, &retirement(&plan, true, &["ssn"])).is_err());
    // Unchecking a preselected field takes it out of the PDF.
    let both = words(&doc(&db, &retirement(&plan, true, &["phone", "email"])).unwrap());
    assert!(both.contains("555-0107") && both.contains("quill@example.com"));
    let unchecked = words(&doc(&db, &retirement(&plan, true, &["email"])).unwrap());
    assert!(!unchecked.contains("555-0107") && unchecked.contains("quill@example.com"));
    assert!(!unchecked.contains("Invented note"), "notes need their own box");
}

#[test]
fn the_compose_window_gets_the_pdf_and_the_agents_address_and_email_is_empty_after() {
    let db = memory();
    settings::set(&db, AGENT_EMAIL, "agent@example.com").unwrap();
    let root = tempfile::tempdir().unwrap();
    let mail = prepare(&db, root.path(), &overview(true), day()).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&root.path().join(FOLDER)), 0o700);
    assert_eq!(mode(Path::new(&mail.path)), 0o600);
    for outcome in [Outcome::Done, Outcome::Cancelled, Outcome::Unavailable] {
        let mail = prepare(&db, root.path(), &overview(true), day()).unwrap();
        let fake = Fake::new(outcome);
        assert_eq!(hand_off(&mail, &fake), outcome);
        let seen = fake.seen.borrow();
        let (got, there) = &seen[0];
        assert!(there, "the PDF is there while compose opens");
        assert_eq!(got.to.as_deref(), Some("agent@example.com"));
        assert_eq!(got.name, "overview.pdf");
        assert_eq!(got.subject, "Overview report, November 2026");
        assert_eq!(got.body, "Attached is the Overview report for November 1, 2026 to November 30, 2026.");
    }
    clear(root.path());
    assert!(left(root.path()).is_empty());
    let egress: i64 = db.query_row("SELECT count(*) FROM ai_egress", [], |r| r.get(0)).unwrap();
    assert_eq!(egress, 0, "a mail handoff isn't AI egress");
}

#[test]
fn after_compose_finishes_email_is_empty() {
    let db = memory();
    let root = tempfile::tempdir().unwrap();
    let mail = prepare(&db, root.path(), &overview(false), day()).unwrap();
    assert_eq!(left(root.path()).len(), 1);
    let fake = Fake::new(Outcome::Done);
    hand_off(&mail, &fake);
    assert_eq!(fake.seen.borrow()[0].0.to, None);
    assert!(left(root.path()).is_empty());
    assert!(root.path().join(FOLDER).exists(), "the folder stays, empty");
}

#[test]
fn a_lock_or_the_next_launch_deletes_what_is_left() {
    let db = memory();
    let root = tempfile::tempdir().unwrap();
    // A crash left one, and another waits for compose when the lock comes.
    prepare(&db, root.path(), &overview(false), day()).unwrap();
    fs::write(root.path().join(FOLDER).join("stray.pdf"), b"%PDF").unwrap();
    assert_eq!(left(root.path()).len(), 2);
    clear(root.path());
    assert!(left(root.path()).is_empty());
    prepare(&db, root.path(), &overview(false), day()).unwrap();
    on_lock(root.path());
    assert!(left(root.path()).is_empty());
    fs::write(root.path().join("keep.txt"), b"mine").unwrap();
    clear(root.path());
    assert!(root.path().join("keep.txt").exists(), "only the email folder goes");
}

#[test]
fn the_fallback_opens_a_new_email_with_no_attachment() {
    assert_eq!(FALLBACK, "Save the PDF and open a new email. Attach the file yourself.");
    let link = mailto(Some("agent@example.com"), "Overview report, November 2026");
    assert_eq!(link, "mailto:agent%40example.com?subject=Overview%20report%2C%20November%202026");
    assert_eq!(
        mailto(None, "Weekly digest, December 2026"),
        "mailto:?subject=Weekly%20digest%2C%20December%202026"
    );
    for word in ["attach", "body", "file"] {
        assert!(!link.to_lowercase().contains(word), "{word}");
    }
}

#[test]
fn every_report_can_be_emailed_with_the_assistant_off() {
    let mut db = memory();
    let plan = retiring(&mut db);
    assert!(!crate::ai::enabled(&db).unwrap(), "the assistant is off");
    for kind in Kind::ALL {
        let mut value = json!({ "report": kind, "from": "2026-11-01", "to": "2026-11-30" });
        if kind == Kind::PlanRetirement {
            value = json!({ "report": kind, "plan": plan });
        }
        // An enrollment period is one whole window that has opened.
        if kind == Kind::Aep {
            value = json!({ "report": kind, "from": "2025-10-15", "to": "2025-12-07" });
        }
        if kind == Kind::Oep {
            value = json!({ "report": kind, "from": "2026-01-01", "to": "2026-03-31" });
        }
        let e = email(value);
        let shown = dialog(&db, &e).unwrap();
        assert_eq!(
            shown.line,
            format!("Opens Mail with {} attached. You choose who it goes to.", kind.file())
        );
        let pdf = render(&doc(&db, &e).unwrap()).unwrap();
        assert!(pdf.starts_with(b"%PDF"), "{kind:?}");
    }
    let undated = email(json!({ "report": "overview" }));
    assert!(doc(&db, &undated).is_err(), "the six reports need their days");
    let planless = email(json!({ "report": "plan_retirement" }));
    assert!(doc(&db, &planless).is_err());
}

#[test]
fn the_digest_prints_its_findings_and_charts() {
    let mut db = memory();
    let findings = json!([{ "text": "Synthetic finding: 12 leads came in.", "chart": { "title": "Leads", "bars": [{ "label": "Week 48", "value": 12 }] } }]);
    let batch = Batch::begin(&mut db, "Digest").unwrap();
    assistant::add_digest(&batch, "2026-W49", &findings).unwrap();
    batch.commit(None).unwrap();
    let text = words(&digest_doc(&db).unwrap());
    for part in
        ["Weekly digest", "Week 2026-W49", "Synthetic finding: 12 leads came in.", "Leads", "Week 48", "12"]
    {
        assert!(text.contains(part), "{part} in {text}");
    }
    let e = email(json!({ "report": "digest" }));
    assert_eq!(subject(&e, day()), "Weekly digest, December 2026");
    assert_eq!(body(&e), "Attached is the weekly digest.");
}

#[test]
fn subjects_name_the_report_and_its_month() {
    assert_eq!(subject(&overview(false), day()), "Overview report, November 2026");
    let retirement = email(json!({ "report": "plan_retirement", "plan": "x", "to": "2025-01-31" }));
    assert_eq!(subject(&retirement, day()), "Plan retirement report, December 2026");
}
