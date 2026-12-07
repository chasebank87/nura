//! PDF files: reports, and the customers affected when a plan retires. Swift draws them in memory.

use rusqlite::Connection;
use serde::Serialize;

use super::{
    super::{Row, assistant, live, plans, rows, today},
    Figure, Name, Request, Unit, export, run,
};
use crate::{
    app::{App, blocking},
    error::{AppError, Reason, Result, invalid},
};

// SAFETY: these match swift/shared/ReportPdf.swift. Swift copies the bytes it is given before returning.
unsafe extern "C" {
    fn ns_pdf_render(json: *const u8, len: isize, out_len: *mut isize) -> *mut u8;
    fn ns_pdf_free(bytes: *mut u8);
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Block {
    Heading { text: String },
    Text { text: String },
    Table { columns: Vec<String>, widths: Vec<f64>, numeric: Vec<usize>, rows: Vec<Vec<String>> },
}

#[derive(Serialize, Debug)]
pub struct Doc {
    pub title: String,
    pub lines: Vec<String>,
    pub blocks: Vec<Block>,
}

pub fn render(doc: &Doc) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(doc).map_err(|_| AppError::Storage)?;
    let mut len = 0isize;
    let bytes = unsafe { ns_pdf_render(json.as_ptr(), json.len() as isize, &mut len) };
    if bytes.is_null() {
        return Err(AppError::Storage);
    }
    let out = unsafe { std::slice::from_raw_parts(bytes, len as usize) }.to_vec();
    unsafe { ns_pdf_free(bytes) };
    Ok(out)
}

/// "$1,234.56", with the sign first.
pub fn dollars(cents: i64) -> String {
    let whole = (cents.unsigned_abs() / 100).to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{}${grouped}.{:02}", if cents < 0 { "-" } else { "" }, cents.unsigned_abs() % 100)
}

fn tenths(n: i64) -> String {
    format!("{}{}.{}", if n < 0 { "-" } else { "" }, n.abs() / 10, n.abs() % 10)
}

fn value(figure: &Figure) -> String {
    let Some(value) = figure.value else { return "Not available".into() };
    let main = match figure.unit {
        Unit::Cents => dollars(value),
        Unit::Days => format!("{} days", tenths(value)),
        Unit::Count => match &figure.base {
            Some(base) => format!("{value} of {}", base.len()),
            None => value.to_string(),
        },
    };
    match figure.percent {
        Some(percent) => format!("{main}, {}%", tenths(percent)),
        None => main,
    }
}

fn left_out(figures: &[&Figure]) -> String {
    let mut parts: Vec<String> = vec![];
    for figure in figures {
        for left in &figure.left_out {
            let part = format!("{} {}", left.ids.len(), left.label);
            if !parts.contains(&part) {
                parts.push(part);
            }
        }
        if !figure.estimated.is_empty() {
            let part = format!("{} estimated from stand-ins", figure.estimated.len());
            if !parts.contains(&part) {
                parts.push(part);
            }
        }
    }
    if parts.is_empty() { "None".into() } else { parts.join(", ") }
}

fn period(figure: &Figure) -> String {
    match (&figure.from, &figure.to) {
        (Some(from), Some(to)) if from == to => from.clone(),
        (Some(from), Some(to)) => format!("{from} to {to}"),
        (None, Some(to)) => format!("Up to {to}"),
        _ => "Now".into(),
    }
}

fn change(figure: &Figure) -> String {
    let Some(c) = &figure.change else { return "No comparison".into() };
    let sign = if c.difference > 0 { "+" } else { "" };
    let amount = match figure.unit {
        Unit::Cents => dollars(c.difference),
        Unit::Days => tenths(c.difference),
        Unit::Count => c.difference.to_string(),
    };
    let percent = c.percent.map(|p| format!(", {sign}{}%", tenths(p))).unwrap_or_default();
    format!("{sign}{amount}{percent} from {} to {}", c.from, c.to)
}

fn strings(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| (*s).to_owned()).collect()
}

fn measure_name(measure: &str) -> &'static str {
    match measure {
        "started" => "Started",
        "ended" => "Ended",
        "in_force" => "In force",
        "commission" | "event_commission" => "Expected commission",
        "residual" => "Expected residual",
        "event_residual" => "Expected monthly residual",
        "event_cost" => "Cost",
        "event_policies" => "Policies",
        "event_ratio" => "Commission for each dollar",
        "sold" => "Policies sold",
        "sold_commission" => "Expected commission",
        "first_residual" => "Monthly residual at start",
        "week_now" => "Chosen year",
        "week_then" => "Year before",
        _ => "Customers or policies",
    }
}

pub fn report_doc(db: &Connection, request: &Request) -> Result<Doc> {
    let report = run(db, request, today())?;
    let year = report.from.get(..4).unwrap_or_default();
    let (title, subtitle) = match request.report {
        Name::Overview => ("Overview".into(), None),
        Name::Trends => ("Monthly trends".into(), None),
        Name::Mix => ("Plan mix".into(), None),
        Name::Funnel => ("Status funnel".into(), None),
        Name::Retention => ("Retention".into(), None),
        Name::Events => ("Event results".into(), None),
        Name::Aep => (
            format!("AEP {year}"),
            Some(format!("Sold {} to {}, taking effect January 1 of the next year.", report.from, report.to)),
        ),
        Name::Oep => (
            format!("OEP {year}"),
            Some(format!("Sold {} to {}, whatever the effective date.", report.from, report.to)),
        ),
    };
    let at = chrono::Local::now().format("%Y-%m-%d %H:%M");
    let mut doc = Doc {
        title,
        lines: vec![
            subtitle.unwrap_or_else(|| format!("{} to {}", report.from, report.to)),
            format!("Calculated {at}. Amounts are expected, not paid."),
        ],
        blocks: vec![],
    };
    let mut sections: Vec<&str> = vec![];
    for figure in &report.figures {
        if !sections.contains(&figure.section) {
            sections.push(figure.section);
        }
    }
    for section in sections {
        let all: Vec<&Figure> = report.figures.iter().filter(|f| f.section == section).collect();
        doc.blocks.push(Block::Heading { text: section.into() });
        let mut measures: Vec<&str> = vec![];
        for figure in &all {
            if !measures.contains(&figure.measure) {
                measures.push(figure.measure);
            }
        }
        if measures.len() > 1 && all.iter().all(|f| !f.group.is_empty()) {
            doc.blocks.push(pivot(&all, &measures));
        } else {
            doc.blocks.push(Block::Table {
                columns: strings(&["Figure", "Period", "Value", "Count", "Left out", "Change"]),
                widths: vec![2.2, 1.6, 1.5, 0.8, 1.8, 1.8],
                numeric: vec![3],
                rows: all
                    .iter()
                    .map(|f| {
                        vec![
                            f.label.clone(),
                            period(f),
                            value(f),
                            f.ids.len().to_string(),
                            left_out(&[f]),
                            change(f),
                        ]
                    })
                    .collect(),
            });
        }
    }
    if report.figures.is_empty() {
        doc.blocks.push(Block::Text { text: "Nothing is in this period.".into() });
    } else {
        doc.blocks.push(Block::Heading { text: "How these figures are made".into() });
        let mut seen: Vec<&str> = vec![];
        for f in &report.figures {
            if !seen.contains(&f.formula) {
                seen.push(f.formula);
                doc.blocks.push(Block::Text { text: format!("{}: {}", f.formula_name, f.how) });
            }
        }
    }
    Ok(doc)
}

/// One row for each month or event, and one column for each measure.
fn pivot(all: &[&Figure], measures: &[&str]) -> Block {
    let mut groups: Vec<&str> = vec![];
    for figure in all {
        if !groups.contains(&figure.group.as_str()) {
            groups.push(&figure.group);
        }
    }
    let mut columns = vec![String::new()];
    columns.extend(measures.iter().map(|m| measure_name(m).to_owned()));
    columns.push("Left out".into());
    let mut widths = vec![1.6];
    widths.extend(measures.iter().map(|_| 1.1));
    widths.push(1.8);
    Block::Table {
        numeric: (1..=measures.len()).collect(),
        rows: groups
            .iter()
            .map(|group| {
                let own: Vec<&Figure> = all.iter().filter(|f| f.group == *group).copied().collect();
                let mut row = vec![own.first().map(|f| f.group_label.clone()).unwrap_or_default()];
                row.extend(
                    measures
                        .iter()
                        .map(|m| own.iter().find(|f| f.measure == *m).map(|f| value(f)).unwrap_or_default()),
                );
                row.push(left_out(&own));
                row
            })
            .collect(),
        columns,
        widths,
    }
}

/// The customer fields the retirement report may add, in the order the picker shows them.
pub const RETIREMENT_FIELDS: &[&str] = &["phone", "email", "address", "birth_date", "notes", "activities"];

/// The retirement report's policy table, which always has the policy number.
pub const RETIREMENT_COLUMNS: &[&str] = &["Policy", "Status", "Effective", "Last day", "Policy number"];

fn text(row: &Row, field: &str) -> String {
    row[field].as_str().unwrap_or_default().to_owned()
}

fn or_none(row: &Row, field: &str) -> String {
    row[field].as_str().unwrap_or("Not set").to_owned()
}

/// The plan's line, its retirement and the counts of affected customers and policies.
fn retirement_lines(db: &Connection, plan: &str, affected: &[serde_json::Value]) -> Result<Vec<String>> {
    let record = live(db, "plan", plan)?;
    let policies: usize = affected.iter().map(|a| a["policies"].as_array().map_or(0, Vec::len)).sum();
    let year = record["plan_year"].as_i64().map_or("unknown year".into(), |y| y.to_string());
    let mut lines = vec![format!("{}, {}, {year}", text(&record, "name"), text(&record, "carrier"))];
    if let Some(on) = record["retired_on"].as_str() {
        lines.push(format!("Retires {on}. {}", text(&record, "retired_reason")));
    }
    let many = |n: usize, one: &str, more: &str| format!("{n} {}", if n == 1 { one } else { more });
    lines.push(format!(
        "{}, {}. Made {}.",
        many(affected.len(), "affected customer", "affected customers"),
        many(policies, "policy", "policies"),
        today()
    ));
    Ok(lines)
}

fn affected_of(db: &Connection, plan: &str) -> Result<Vec<serde_json::Value>> {
    let affected = serde_json::to_value(plans::affected(db, plan)?).map_err(|_| AppError::Storage)?;
    Ok(affected.as_array().cloned().unwrap_or_default())
}

/// The plan retirement report without its client list: the plan, the retirement date and the counts. It
/// names no customer and holds no policy number. Emailing it starts with this.
pub fn retirement_summary_doc(db: &Connection, plan: &str) -> Result<Doc> {
    let affected = affected_of(db, plan)?;
    let lines = retirement_lines(db, plan, &affected)?;
    let blocks = vec![Block::Text { text: "The client list isn't in this PDF.".into() }];
    Ok(Doc { title: "Plan retirement report".into(), lines, blocks })
}

/// Affected policies, with only the customer fields the user chose.
pub fn retirement_doc(db: &Connection, plan: &str, fields: &[String]) -> Result<Doc> {
    if fields.iter().any(|f| !RETIREMENT_FIELDS.contains(&f.as_str())) {
        return invalid("fields", Reason::NotAllowed);
    }
    let wants = |field: &str| fields.iter().any(|f| f == field);
    let affected = affected_of(db, plan)?;
    let lines = retirement_lines(db, plan, &affected)?;
    let mut blocks = vec![];
    if affected.is_empty() {
        blocks.push(Block::Text {
            text: "No policy on this plan is pending, in force or of unknown date.".into(),
        });
    }
    for one in &affected {
        let id = one["customer_id"].as_str().unwrap_or_default();
        let customer = live(db, "customer", id)?;
        blocks.push(Block::Heading { text: text(&customer, "name") });
        if one["do_not_contact"] == true {
            blocks.push(Block::Text { text: "Do not contact".into() });
        }
        let names = [("phone", "Phone"), ("email", "Email"), ("address", "Address"), ("birth_date", "Born")];
        let mut facts: Vec<String> = names
            .iter()
            .filter(|(field, _)| wants(field))
            .map(|(field, name)| format!("{name}: {}", or_none(&customer, field)))
            .collect();
        if wants("address") {
            facts.push(format!("ZIP: {}", or_none(&customer, "zip")));
        }
        if !facts.is_empty() {
            blocks.push(Block::Text { text: facts.join("\n") });
        }
        let empty = vec![];
        let list = one["policies"].as_array().unwrap_or(&empty);
        blocks.push(Block::Table {
            columns: strings(RETIREMENT_COLUMNS),
            widths: vec![2.4, 1.2, 1.1, 1.1, 1.4],
            numeric: vec![],
            rows: list
                .iter()
                .map(|p| {
                    let get = |field: &str| p[field].as_str().unwrap_or("Not set").to_owned();
                    let state = match (p["in_force"].as_i64(), p["state"].as_str().unwrap_or_default()) {
                        (None, _) => "Needs a date",
                        (Some(1), _) => "In force",
                        (_, "pending") => "Pending",
                        (_, "scheduled") => "Scheduled",
                        (_, "cancelled") => "Cancelled",
                        _ => "Active",
                    };
                    vec![
                        get("plan_name"),
                        state.into(),
                        get("effective_date"),
                        get("end_date"),
                        get("policy_number"),
                    ]
                })
                .collect(),
        });
        if wants("notes") {
            if let Some(notes) = customer["notes"].as_str() {
                blocks.push(Block::Text { text: format!("Customer notes: {notes}") });
            }
            for p in list {
                let policy = live(db, "policy", p["id"].as_str().unwrap_or_default())?;
                if let Some(notes) = policy["notes"].as_str() {
                    blocks.push(Block::Text {
                        text: format!("Policy notes, {}: {notes}", text(&policy, "plan_name")),
                    });
                }
            }
        }
        if wants("activities") {
            for a in rows(
                db,
                "SELECT a.date, a.notes, t.name FROM activity a JOIN activity_type t ON t.id = a.type_id
                 WHERE a.customer_id = ?1 AND a.deleted_at IS NULL ORDER BY a.date DESC, a.created_at DESC",
                [id],
            )? {
                let what = format!("{} {}", text(&a, "date"), text(&a, "name"));
                let notes = text(&a, "notes");
                blocks.push(Block::Text {
                    text: if notes.is_empty() { what } else { format!("{what}: {notes}") },
                });
            }
        }
    }
    Ok(Doc { title: "Plan retirement report".into(), lines, blocks })
}

/// The newest weekly digest: each finding's sentence, with its chart's figures. Findings name no customer.
pub fn digest_doc(db: &Connection) -> Result<Doc> {
    let mut doc = Doc { title: "Weekly digest".into(), lines: vec![], blocks: vec![] };
    let Some(week) = assistant::digests(db, 1)?.into_iter().next() else {
        doc.blocks.push(Block::Text { text: "There is no weekly digest yet.".into() });
        return Ok(doc);
    };
    doc.lines.push(format!("Week {}. Made {}.", week.week, today()));
    let findings = week.findings.as_array().cloned().unwrap_or_default();
    if findings.is_empty() {
        doc.blocks.push(Block::Text { text: "Nothing needed your attention this week.".into() });
    }
    for finding in &findings {
        doc.blocks.push(Block::Text { text: finding["text"].as_str().unwrap_or_default().to_owned() });
        let chart = &finding["chart"];
        let Some(bars) = chart["bars"].as_array() else { continue };
        doc.blocks.push(Block::Table {
            columns: vec![chart["title"].as_str().unwrap_or_default().to_owned(), "Value".into()],
            widths: vec![3.0, 1.0],
            numeric: vec![1],
            rows: bars
                .iter()
                .map(|b| {
                    vec![
                        b["label"].as_str().unwrap_or_default().to_owned(),
                        b["value"].as_i64().map(|v| v.to_string()).unwrap_or_default(),
                    ]
                })
                .collect(),
        });
    }
    Ok(doc)
}

/// Returns false when the user cancels the save panel.
#[tauri::command]
pub async fn report_pdf(shared: App<'_>, request: Request) -> Result<bool> {
    blocking(&shared, move |s, epoch| {
        let name = match request.report {
            Name::Overview => c"overview.pdf",
            Name::Trends => c"monthly-trends.pdf",
            Name::Mix => c"plan-mix.pdf",
            Name::Funnel => c"status-funnel.pdf",
            Name::Retention => c"retention.pdf",
            Name::Events => c"event-results.pdf",
            Name::Aep => c"aep.pdf",
            Name::Oep => c"oep.pdf",
        };
        export::save_as(s, epoch, name, || {
            let doc = report_doc(s.vault().require_open()?, &request)?;
            render(&doc).map(Into::into)
        })
    })
    .await
}

#[tauri::command]
pub async fn retirement_pdf(shared: App<'_>, plan: String, fields: Vec<String>) -> Result<bool> {
    blocking(&shared, move |s, epoch| {
        export::save_as(s, epoch, c"plan-retirement.pdf", || {
            let doc = retirement_doc(s.vault().require_open()?, &plan, &fields)?;
            render(&doc).map(Into::into)
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{
        super::tests::{customer, policy, put},
        *,
    };
    use crate::{row, vault::db::memory};
    use chrono::Datelike;
    use serde_json::Value;

    unsafe extern "C" {
        fn ns_pdf_read_for_test(bytes: *const u8, len: isize, out: *mut u8, cap: isize) -> isize;
    }

    /// The text of each page as PDFKit reads it, and how many characters cover another.
    fn read(doc: &Doc) -> (Vec<String>, i64) {
        let pdf = render(doc).unwrap();
        let mut out = vec![0u8; 4 << 20];
        let len = unsafe {
            ns_pdf_read_for_test(pdf.as_ptr(), pdf.len() as isize, out.as_mut_ptr(), out.len() as isize)
        };
        let json: Value = serde_json::from_slice(&out[..len as usize]).unwrap();
        let pages =
            json["pages"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_owned()).collect();
        (pages, json["overlaps"].as_i64().unwrap())
    }

    fn words(n: usize, mark: &str) -> Vec<String> {
        (0..n).map(|i| format!("{mark}{i:04}")).collect()
    }

    /// Every word once and in order, with nothing on top of anything else.
    fn holds(doc: &Doc, expected: &[String], mark: &str) -> usize {
        let (pages, overlaps) = read(doc);
        let text = pages.join("\n");
        let found: Vec<&str> = text.split_whitespace().filter(|w| w.starts_with(mark)).collect();
        assert_eq!(found, expected);
        assert_eq!(overlaps, 0);
        pages.len()
    }

    #[test]
    fn money_reads_as_dollars() {
        assert_eq!(dollars(123_456_789), "$1,234,567.89");
        assert_eq!((dollars(5), dollars(-100_000)), ("$0.05".into(), "-$1,000.00".into()));
    }

    #[test]
    fn long_text_wraps_over_pages_without_overlap() {
        let all = words(2500, "qz");
        let doc = Doc {
            title: "Long".into(),
            lines: vec![],
            blocks: vec![Block::Text { text: all.join(" ") }, Block::Heading { text: "After".into() }],
        };
        assert!(holds(&doc, &all, "qz") > 3);
        assert!(read(&doc).0.last().unwrap().contains("After"));
    }

    #[test]
    fn a_cell_taller_than_a_page_goes_on_and_rows_never_overlap() {
        let all = words(900, "qz");
        let mut rows = vec![vec!["first".into(), all.join(" ")]];
        rows.extend((0..80).map(|i| vec![format!("row {i}"), "two words that wrap ".repeat(6)]));
        let doc = Doc {
            title: "Table".into(),
            lines: vec![],
            blocks: vec![Block::Table {
                columns: strings(&["Name", "Text"]),
                widths: vec![1.0, 1.0],
                numeric: vec![],
                rows,
            }],
        };
        assert!(holds(&doc, &all, "qz") > 3);
        assert!(read(&doc).0.join("").contains("row 79"));
    }

    #[test]
    fn any_script_and_a_word_without_spaces_survive() {
        let long = "W".repeat(400);
        let doc = Doc {
            title: "Zoë Nuñez".into(),
            lines: vec!["Łukasz Đặng, Ελένη, Иван".into()],
            blocks: vec![
                Block::Text { text: "李小龍 🌊 naïve façade".into() },
                Block::Text { text: long.clone() },
                Block::Text { text: "one\ntwo\n\nthree".into() },
            ],
        };
        let (pages, overlaps) = read(&doc);
        let text = pages.join("\n");
        for part in ["Zoë Nuñez", "Łukasz Đặng", "Ελένη", "Иван", "李小龍", "naïve façade", "three"]
        {
            assert!(text.contains(part), "{part}");
        }
        assert_eq!(text.matches('W').count(), 400);
        assert_eq!(overlaps, 0);
    }

    #[test]
    fn every_report_prints_its_figures_and_formulas() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        policy(&mut db, &ann, "active", "2026-01-01", "");
        policy(&mut db, &ann, "active", "", "");
        put(
            &mut db,
            "event",
            row! { "name" => "Open house", "kind" => "seminar", "date" => today().to_string(), "cost_booth" => 41200 },
        );
        for (report, expected) in [
            (Name::Overview, "Policies in force"),
            (Name::Trends, "Expected residual"),
            (Name::Mix, "Medicare Advantage"),
            (Name::Funnel, "Entered Lead"),
            (Name::Retention, "Policies kept"),
            (Name::Events, "$412.00"),
        ] {
            let day = today().to_string();
            let request = Request { report, from: day.clone(), to: day, group: None, status: None };
            let (pages, overlaps) = read(&report_doc(&db, &request).unwrap());
            let text = pages.join("\n");
            assert!(text.contains(expected), "{report:?} {text}");
            let (_, made) = text.split_once("How these figures are made").unwrap();
            assert!(!made.contains('_') && !made.contains(" ("), "{report:?} {made}");
            assert_eq!(overlaps, 0, "{report:?}");
        }
        // Last year's windows have always opened.
        let year = today().year() - 1;
        let sold = policy(&mut db, &ann, "active", &format!("{}-01-01", year + 1), "");
        db.execute("UPDATE policy SET sale_date = ?2 WHERE id = ?1", [sold, format!("{year}-11-02")])
            .unwrap();
        for (report, from, to, expected) in [
            (Name::Aep, format!("{year}-10-15"), format!("{year}-12-07"), format!("AEP {year}")),
            (Name::Oep, format!("{year}-01-01"), format!("{year}-03-31"), "Policies sold".into()),
        ] {
            let request = Request { report, from, to, group: None, status: None };
            let (pages, overlaps) = read(&report_doc(&db, &request).unwrap());
            let text = pages.join("\n");
            assert!(text.contains(&expected) && text.contains("Week by week"), "{report:?} {text}");
            let (_, made) = text.split_once("How these figures are made").unwrap();
            assert!(!made.contains('_') && !made.contains(" ("), "{report:?} {made}");
            assert_eq!(overlaps, 0, "{report:?}");
        }
    }

    fn retiring(db: &mut Connection) -> String {
        let plan = put(
            db,
            "plan",
            row! { "name" => "Old plan", "plan_type_id" => "pt-drug", "carrier" => "Acme", "retired_on" => "2026-12-31", "retired_reason" => "Carrier left" },
        );
        let ann = put(
            db,
            "customer",
            row! { "name" => "Ann Quill", "phone" => "555-0107", "email" => "ann@example.com", "birth_date" => "1950-02-03",
            "notes" => words(1500, "qz").join(" "), "do_not_contact" => 1 },
        );
        let live = policy(db, &ann, "active", "2026-01-01", "");
        let over = policy(db, &ann, "ended", "2025-01-01", "2025-12-31");
        for id in [live, over] {
            db.execute("UPDATE policy SET plan_id = ?1 WHERE id = ?2", [&plan, &id]).unwrap();
        }
        put(
            db,
            "activity",
            row! { "type_id" => "at-call", "date" => "2026-02-01", "notes" => "Asked about drugs", "customer_id" => ann },
        );
        plan
    }

    #[test]
    fn retirement_defaults_leave_out_birth_notes_and_activities() {
        let mut db = memory();
        let plan = retiring(&mut db);
        let text = read(&retirement_doc(&db, &plan, &strings(&["phone", "email"])).unwrap()).0.join("\n");
        for part in [
            "Old plan",
            "Carrier left",
            "Ann Quill",
            "555-0107",
            "ann@example.com",
            "In force",
            "Do not contact",
            "1 affected customer, 1 policy",
        ] {
            assert!(text.contains(part), "{part}");
        }
        for part in ["1950", "qz0000", "Asked about drugs", "2025-12-31"] {
            assert!(!text.contains(part), "{part}");
        }
        let text = read(&retirement_doc(&db, &plan, &[]).unwrap()).0.join("\n");
        assert!(!text.contains("555-0107"));
        assert!(retirement_doc(&db, &plan, &strings(&["ssn"])).is_err());
    }

    #[test]
    fn retirement_holds_all_of_long_notes() {
        let mut db = memory();
        let plan = retiring(&mut db);
        let doc = retirement_doc(&db, &plan, &strings(&["birth_date", "notes", "activities"])).unwrap();
        assert!(holds(&doc, &words(1500, "qz"), "qz") > 1);
        let text = read(&doc).0.join("\n");
        assert!(text.contains("1950-02-03") && text.contains("Asked about drugs"));
    }
}
