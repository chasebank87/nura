//! Draws invented printouts, reads them with Vision, and follows them to customers. Nothing here uses a
//! camera or a scanner.

use std::{
    fs,
    path::Path,
    sync::{Mutex, MutexGuard, atomic::AtomicU64},
    time::Instant,
};

use rusqlite::Connection;

use super::{
    accept::{Choice, Outcome},
    commands::{Added, add_one, discard, finish, status},
    fields::Mark,
    layout::{Doubt, Manual, Word},
    records::{self, Decision, Detail, Summary},
    vision::test::{Piece, draw},
    *,
};
use crate::{
    records::{Row, customers, live, rows, undo},
    row,
};

/// One at a time, because reading is a single job in the app.
static ONE: Mutex<()> = Mutex::new(());

pub struct Bench {
    dir: tempfile::TempDir,
    pub shared: Shared,
    _one: MutexGuard<'static, ()>,
}

const PHRASE: &str = "orchard teacup sunday";

/// A printed list of three invented customers, for tests outside this module.
pub fn printout() -> Vec<u8> {
    draw(&[one()], 0.0, false)
}

/// Reading is one job at a time in the app, so tests that read take turns.
pub fn one_at_a_time() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Bench {
    pub fn new() -> Self {
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create(PHRASE).unwrap();
        let shared = Shared {
            vault: Mutex::new(vault),
            activity: Mutex::new(Instant::now()),
            epoch: AtomicU64::new(0),
            window: AtomicU64::new(0),
        };
        Self { dir, shared, _one: one }
    }

    pub fn db<T>(&self, work: impl FnOnce(&mut Connection) -> T) -> T {
        work(self.shared.vault().require_open_mut().unwrap())
    }

    pub fn start(&self) {
        self.db(|db| start(db, true)).unwrap();
    }

    pub fn add(&self, name: &str, bytes: &[u8]) -> Added {
        add_one(&self.shared, 0, name, Ok(bytes)).unwrap()
    }

    pub fn scan(&self, files: &[Vec<u8>]) {
        self.start();
        for file in files {
            self.add("printout", file);
        }
        read(&self.shared, 0).unwrap();
    }

    pub fn confirm(&self) {
        for group in self.db(|db| records::groups(db)).unwrap() {
            self.db(|db| records::matched(db, &group.signature, &group.mapping, None)).unwrap();
        }
    }

    /// Says that values are right which only two looks read differently. Reading can change with macOS.
    fn settle_looks(&self) {
        for record in self.list() {
            let detail = self.db(|db| records::detail(db, &record.id)).unwrap();
            for read in &detail.reads {
                let looks = |m: &Mark| matches!(m, Mark::Disagree | Mark::LowConfidence);
                if !read.marks.is_empty() && read.marks.iter().all(looks) {
                    self.db(|db| records::settle(db, &record.id, read.field, true)).unwrap();
                }
            }
        }
    }

    pub fn list(&self) -> Vec<Summary> {
        self.db(|db| records::summaries(db)).unwrap()
    }

    pub fn detail(&self, name: &str) -> Detail {
        let list = self.list();
        let found = list.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("{name} in {list:?}"));
        self.db(|db| records::detail(db, &found.id)).unwrap()
    }

    pub fn approve(&self, id: &str) -> Result<()> {
        self.db(|db| records::decide(db, id, Decision { state: "approved".into(), ..Decision::default() }))
    }

    pub fn decide(
        &self,
        id: &str,
        state: &str,
        action: &str,
        target: Option<&str>,
        fields: &[&str],
    ) -> Result<()> {
        let decision = Decision {
            state: state.into(),
            action: Some(action.into()),
            target: target.map(str::to_owned),
            fields: fields.iter().map(|f| (*f).to_owned()).collect(),
        };
        self.db(|db| records::decide(db, id, decision))
    }

    pub fn finish(&self, keep: bool, end: bool) -> Outcome {
        finish(&self.shared, 0, &Choice { status: "lead".into(), keep, finish: end }).unwrap()
    }

    pub fn customers(&self) -> Vec<Row> {
        self.db(|db| rows(db, "SELECT * FROM customer WHERE deleted_at IS NULL ORDER BY name", [])).unwrap()
    }
}

fn value<'a>(detail: &'a Detail, field: &str) -> Option<&'a str> {
    detail.reads.iter().find(|r| r.field == field)?.value.as_deref()
}

fn marks(detail: &Detail, field: &str) -> Vec<Mark> {
    detail.reads.iter().find(|r| r.field == field).map(|r| r.marks.clone()).unwrap_or_default()
}

const XS: [f64; 5] = [60.0, 400.0, 590.0, 830.0, 1330.0];

fn row_at(y: f64, texts: [&'static str; 5]) -> Vec<Piece> {
    XS.iter().zip(texts).filter(|(_, t)| !t.is_empty()).map(|(x, t)| (*x, y, 24.0, t)).collect()
}

const HEAD: [&str; 5] = ["Name", "DOB", "Phone", "Address", "SSN"];

fn table_page(title: &'static str, people: &[[&'static str; 5]], foot: &'static str) -> Vec<Piece> {
    let mut page: Vec<Piece> = vec![(600.0, 60.0, 30.0, title), (60.0, 100.0, 18.0, "Printed on 12/01/2026")];
    page.extend(row_at(170.0, HEAD));
    for (i, person) in people.iter().enumerate() {
        page.extend(row_at(250.0 + 80.0 * i as f64, *person));
    }
    page.push((780.0, 1050.0, 18.0, foot));
    page
}

fn one() -> Vec<Piece> {
    let mut page = table_page(
        "Example Agency Customers",
        &[
            ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040", "900-12-3456"],
            ["FINCH, HAROLD", "01/30/51", "(555) 555-0107", "9 Oak Ave, Hamilton OH", "900-12-3457"],
            ["PARK, JOAN", "07/04/1949", "(555) 555-01", "77 Birch Road Apartment 4", "900-12-3458"],
        ],
        "Page 1 of 2",
    );
    // The address of the last person goes on below.
    page.push((830.0, 438.0, 24.0, "Oxford OH 45056"));
    page
}

fn two() -> Vec<Piece> {
    let mut page = table_page(
        "Example Agency Customers",
        &[
            ["VALE, EDWARD", "02/03/1950", "(555) 555-0110", "3 Pine Ct, Mason OH 45040", "900-12-3459"],
            ["MOSS, FLORA", "02/04/1952", "(555) 555-0111", "4 Pine Ct, Mason OH 45040", "900-12-3460"],
        ],
        "Page 2 of 2",
    );
    page.push((60.0, 480.0, 24.0, "Total customers: 5"));
    page
}

/// Every file below a folder that holds one of these texts in the open.
fn readable(dir: &Path, words: &[&str]) -> Vec<String> {
    let mut out = vec![];
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(readable(&path, words));
        } else {
            let bytes = fs::read(&path).unwrap_or_default();
            let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
            if words.iter().any(|w| has(w.as_bytes())) || has(b"%PDF-") || has(b"JFIF") || has(b"\x89PNG") {
                out.push(path.display().to_string());
            }
        }
    }
    out
}

fn files_in(dir: &Path) -> usize {
    fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

#[test]
fn a_printed_book_becomes_customers() {
    let bench = Bench::new();
    // The first page lies on its side and the second one leans a little.
    bench.scan(&[draw(&[one()], 90.0, false), draw(&[two()], 2.0, false)]);

    let shown = status(&bench.shared).unwrap();
    assert!(shown.groups.len() == 1 && shown.totals.read == 2, "{:?}", shown.groups);
    let group = &shown.groups[0];
    assert_eq!(group.headings, HEAD);
    assert_eq!(group.secret, [false, false, false, false, true]);
    assert_eq!(group.mapping[4], None);
    assert!(group.samples[4].iter().all(|s| s == secret::HIDDEN));
    let names: Vec<String> = bench.list().into_iter().map(|r| r.name).collect();
    assert_eq!(names, ["RUTH ALVAREZ", "HAROLD FINCH", "JOAN PARK", "EDWARD VALE", "FLORA MOSS"]);

    let ruth = bench.detail("RUTH ALVAREZ");
    assert_eq!(value(&ruth, "birth_date"), Some("1958-04-12"));
    assert_eq!(value(&ruth, "phone"), Some("(555) 555-0142"));
    assert_eq!(value(&ruth, "address"), Some("12 Elm St, Mason OH 45040"));
    let name = &ruth.reads[0];
    assert_eq!((name.read.as_str(), name.reordered), ("ALVAREZ, RUTH", true));
    // The page was straightened, so the name is near the top left of the picture that is shown.
    assert!(name.spots[0].x < 0.1 && name.spots[0].y < 0.2, "{:?}", name.spots);
    let harold = bench.detail("HAROLD FINCH");
    assert_eq!(
        (value(&harold, "birth_date"), marks(&harold, "birth_date")),
        (None, vec![Mark::TwoDigitYear])
    );
    let joan = bench.detail("JOAN PARK");
    assert!(marks(&joan, "phone").contains(&Mark::PhoneLength));
    let address = joan.reads.iter().find(|r| r.field == "address").unwrap();
    assert_eq!(
        (address.value.as_deref(), address.spots.len()),
        (Some("77 Birch Road Apartment 4 Oxford OH 45056"), 2)
    );

    // Nothing is approved before the matching is confirmed, or with an open mark.
    assert!(bench.approve(&ruth.id).is_err());
    bench.confirm();
    bench.settle_looks();
    assert!(bench.approve(&harold.id).is_err());
    let clear = bench.list().iter().filter(|r| r.clear).count();
    assert_eq!(clear, 3, "{:?}", bench.list());
    assert_eq!(bench.db(|db| records::approve_clear(db, 2)), Err(AppError::Conflict));
    bench.db(|db| records::approve_clear(db, 3)).unwrap();
    bench.db(|db| records::edit(db, &harold.id, "birth_date", Some("1951-01-30"))).unwrap();
    bench.approve(&harold.id).unwrap();
    bench
        .db(|db| records::decide(db, &joan.id, Decision { state: "skipped".into(), ..Decision::default() }))
        .unwrap();

    let done = bench.finish(false, true);
    let t = &done.totals;
    assert_eq!((t.found, t.added, t.updated, t.skipped, t.open, t.approved), (5, 4, 0, 1, 0, 0));
    assert_eq!(t.found, t.added + t.updated + t.skipped + t.open + t.approved);
    let people = bench.customers();
    assert_eq!(people.len(), 4);
    assert!(people.iter().all(|p| p["status"] == "lead" && p["permission"] == "unknown"));
    assert_eq!(people[2]["birth_date"], "1951-01-30");
    assert!(
        !bench
            .db(|db| serde_json::to_string(&rows(db, "SELECT * FROM change", []).unwrap()).unwrap())
            .contains("900-12")
    );

    // The pictures and the text are gone.
    assert_eq!(files_in(&bench.dir.path().join("vault/scan/files")), 0);
    for table in ["scan", "scan_page", "scan_group", "scan_record"] {
        let n: i64 =
            bench.db(|db| db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap());
        assert_eq!(n, 0, "{table}");
    }
    bench.db(|db| undo(db, &done.receipt.unwrap().batch)).unwrap();
    assert!(bench.customers().is_empty());
}

#[test]
fn a_pdf_is_read_like_paper_and_the_same_layout_is_remembered() {
    let bench = Bench::new();
    let small = |page: Vec<Piece>| {
        page.into_iter().map(|(x, y, s, t)| (x / 2.0, y / 2.0, s / 2.0, t)).collect::<Vec<_>>()
    };
    let pdf = draw(&[small(one()), small(two())], 0.0, true);
    bench.start();
    assert_eq!(bench.add("book.pdf", &pdf), Added { pages: 2, problem: None });
    read(&bench.shared, 0).unwrap();
    assert_eq!(bench.list().len(), 5);
    let mut mapping = bench.db(|db| records::groups(db)).unwrap()[0].mapping.clone();
    assert!(!bench.db(|db| records::groups(db)).unwrap()[0].remembered);
    mapping[3] = None;
    mapping[2] = Some("notes".into());
    let signature = bench.db(|db| records::groups(db)).unwrap()[0].signature.clone();
    bench.db(|db| records::matched(db, &signature, &mapping, None)).unwrap();
    let ruth = bench.detail("RUTH ALVAREZ");
    assert_eq!((value(&ruth, "address"), value(&ruth, "notes")), (None, Some("(555) 555-0142")));
    bench.settle_looks();
    bench.db(|db| records::approve_clear(db, 4)).unwrap();
    bench.finish(false, true);

    // The same pages again: the layout is known, every record asks, and nothing is added by itself.
    bench.scan(&[pdf]);
    let shown = status(&bench.shared).unwrap();
    let text = serde_json::to_string(&shown).unwrap();
    assert_eq!(text.matches("\"seen\":true").count(), 2);
    assert!(shown.groups[0].remembered && !shown.groups[0].confirmed);
    assert_eq!(shown.groups[0].mapping, mapping);
    bench.confirm();
    assert!(bench.list().iter().all(|r| !r.clear));
    let ruth = bench.detail("RUTH ALVAREZ");
    assert!(ruth.seen && ruth.likely.iter().any(|l| l.name == "RUTH ALVAREZ"));
    bench.db(|db| records::settle(db, &ruth.id, "record", true)).unwrap();
    assert_eq!(bench.approve(&ruth.id), invalid("action", Reason::Required));
    discard(&bench.shared).unwrap();
    assert_eq!(bench.customers().len(), 4);
}

#[test]
fn a_labeled_form_and_a_page_without_structure() {
    let bench = Bench::new();
    let mut form: Vec<Piece> = vec![(600.0, 60.0, 30.0, "Customer details")];
    for (at, name, born, phone) in [
        (160.0, "Ruth Alvarez", "04/12/1958", "(555) 555-0142"),
        (560.0, "Harold Finch", "01/30/1951", "(555) 555-0107"),
    ] {
        form.extend([
            (80.0, at, 26.0, "Name:"),
            (330.0, at, 26.0, name),
            (900.0, at, 26.0, "Date of Birth:"),
            (1150.0, at, 26.0, born),
            (80.0, at + 60.0, 26.0, "Address:"),
            (330.0, at + 60.0, 26.0, "12 Elm St"),
            (330.0, at + 100.0, 26.0, "Mason OH 45040"),
            (80.0, at + 160.0, 26.0, "Phone:"),
            (330.0, at + 160.0, 26.0, phone),
            (900.0, at + 160.0, 26.0, "SSN:"),
            (1150.0, at + 160.0, 26.0, "900-12-3456"),
        ]);
    }
    let note: Vec<Piece> =
        vec![(80.0, 200.0, 30.0, "Remember the bake sale"), (80.0, 260.0, 30.0, "and bring the blue table")];
    bench.scan(&[draw(&[form], 0.0, false), draw(&[note], 0.0, false), draw(&[vec![]], 0.0, false)]);
    let shown = status(&bench.shared).unwrap();
    assert_eq!((shown.totals.read, shown.totals.unread), (2, 1), "a blank page is listed as unread");
    let text = serde_json::to_string(&shown).unwrap();
    assert_eq!(text.matches("\"unclear\":true").count(), 1, "{text}");
    assert_eq!(shown.groups[0].headings, ["Name", "Date of Birth", "Address", "Phone", "SSN"]);
    let ruth = bench.detail("Ruth Alvarez");
    assert_eq!(value(&ruth, "birth_date"), Some("1958-04-12"));
    assert_eq!(value(&ruth, "address"), Some("12 Elm St Mason OH 45040"));
    assert_eq!(value(&bench.detail("Harold Finch"), "phone"), Some("(555) 555-0107"));
    // Every text that is kept. Places are numbers, and their digits can hold the same four by chance.
    let stored: Vec<String> = bench.db(|db| {
        rows(
            db,
            "SELECT words AS kept FROM scan_page WHERE words IS NOT NULL UNION ALL SELECT cells FROM scan_record",
            [],
        )
        .unwrap()
        .iter()
        .flat_map(|r| texts(&serde_json::from_str(r["kept"].as_str().unwrap()).unwrap()))
        .collect()
    });
    let leaked: Vec<&String> = stored.iter().filter(|t| t.contains("3456")).collect();
    assert!(
        leaked.is_empty(),
        "the invented number 900-12-3456 must be in no stored text, and it is in {leaked:?}"
    );
    assert!(stored.iter().any(|t| t.contains("0107")), "the check sees the stored text: {stored:?}");

    // Marked by hand, the page gives a record.
    let page: String = bench.db(|db| {
        db.query_row("SELECT id FROM scan_page WHERE words LIKE '%bake%'", [], |r| r.get(0)).unwrap()
    });
    let manual = Manual { dividers: vec![0.2], starts: vec![0], heading: None };
    bench
        .db(|db| {
            set_manual(db, std::slice::from_ref(&page), Some(&Manual { starts: vec![], ..manual.clone() }))
        })
        .unwrap_err();
    bench.db(|db| set_manual(db, &[page], Some(&manual))).unwrap();
    assert_eq!(bench.list().len(), 3);
    let group = bench.db(|db| records::groups(db)).unwrap().pop().unwrap();
    assert_eq!(group.mapping, [None, None], "columns without a name are never guessed");
}

#[test]
fn updates_change_only_chosen_values_and_twins_need_a_choice() {
    let bench = Bench::new();
    let old = row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "phone" => "555-000-1111", "email" => "r@e.co" };
    let ruth = bench.db(|db| customers::save(db, None, old, None, None)).unwrap().id.unwrap();
    let people = [
        ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St", ""],
        ["FINCH, HAROLD", "01/30/1951", "(555) 555-0107", "9 Oak Ave", ""],
        ["FINCH, HARRY", "01/30/1952", "(555) 555-0107", "9 Oak Ave", ""],
        ["MOSS, FLORA", "02/04/1952", "(555) 555-0111", "4 Pine Ct", ""],
    ];
    bench.scan(&[draw(&[table_page("Customers", &people, "Page 1 of 1")], 0.0, false)]);
    bench.confirm();
    // macOS 15 reads "FINCH. HARRY" in one look and marks the name. This test is about updates.
    bench.settle_looks();
    let twins: Vec<usize> = bench.list().iter().map(|r| r.twins).collect();
    assert_eq!(twins, [1, 1, 1, 0]);
    let found = bench.detail("RUTH ALVAREZ");
    assert_eq!(found.likely[0].id, ruth);
    assert_eq!(bench.approve(&found.id), invalid("action", Reason::Required));
    let differ =
        bench.db(|db| records::differences(db, &records::one(db, &found.id).unwrap(), &ruth)).unwrap();
    assert_eq!(differ.iter().map(|d| d.field).collect::<Vec<_>>(), ["name", "phone", "address"]);
    assert_eq!(
        bench.decide(&found.id, "approved", "update", Some(&ruth), &[]),
        invalid("fields", Reason::Required)
    );
    assert!(bench.decide(&found.id, "approved", "update", Some(&ruth), &["email"]).is_err());
    bench.decide(&found.id, "approved", "update", Some(&ruth), &["phone"]).unwrap();
    // Nobody else can update the same customer, and one of the twins is left out.
    let harold = bench.detail("HAROLD FINCH");
    assert!(bench.decide(&harold.id, "approved", "update", Some(&ruth), &["phone"]).is_err());
    bench.decide(&harold.id, "skipped", "add", None, &[]).unwrap();
    assert_eq!(bench.detail("HARRY FINCH").likely.len(), 0, "a skipped record is nobody's twin");
    bench.approve(&bench.detail("HARRY FINCH").id).unwrap();
    bench.approve(&bench.detail("FLORA MOSS").id).unwrap();

    // The customer changed meanwhile, so the update is asked again and nothing is added.
    bench
        .db(|db| customers::save(db, Some(ruth.clone()), row! { "phone" => "555-000-2222" }, None, None))
        .unwrap();
    let held = bench.finish(false, false);
    assert!(held.reopened == 1 && held.receipt.is_none());
    assert_eq!(bench.customers().len(), 1);
    bench.decide(&found.id, "approved", "update", Some(&ruth), &["phone"]).unwrap();
    let done = bench.finish(false, false);
    assert_eq!((done.totals.added, done.totals.updated, done.totals.skipped), (2, 1, 1));
    let row = bench.db(|db| live(db, "customer", &ruth)).unwrap();
    assert_eq!(
        (row["name"].as_str(), row["phone"].as_str(), row["email"].as_str(), row["address"].is_null()),
        (Some("Ruth Alvarez"), Some("(555) 555-0142"), Some("r@e.co"), true)
    );
    assert!(records_locked(&bench, &found.id));
    // Undo brings all of it back, also in the scan that is still open.
    bench.db(|db| undo(db, &done.receipt.unwrap().batch)).unwrap();
    assert_eq!(bench.db(|db| live(db, "customer", &ruth)).unwrap()["phone"], "555-000-2222");
    assert_eq!(bench.customers().len(), 1);
    assert_eq!(bench.list().iter().filter(|r| r.state == "approved").count(), 3);
}

/// The texts in a stored value, without its numbers.
fn texts(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(text) => vec![text.clone()],
        serde_json::Value::Array(all) => all.iter().flat_map(texts).collect(),
        serde_json::Value::Object(all) => all.values().flat_map(texts).collect(),
        _ => vec![],
    }
}

fn records_locked(bench: &Bench, id: &str) -> bool {
    bench.db(|db| records::edit(db, id, "name", Some("X"))) == Err(AppError::Conflict)
}

#[test]
fn nothing_readable_is_on_disk_and_a_lock_keeps_the_scan() {
    let bench = Bench::new();
    let words = ["ALVAREZ", "555-0142", "Elm St"];
    let people = [["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St", ""]];
    let picture = draw(&[table_page("Customers", &people, "Page 1 of 1")], 0.0, false);
    bench.start();
    bench.add("a.png", &picture);
    bench.add("b.png", &draw(&[two()], 0.0, false));
    assert_eq!(readable(bench.dir.path(), &words), [""; 0]);
    // A lock raises the epoch first. Reading stops and nothing is half done.
    bench.shared.epoch.store(1, Ordering::SeqCst);
    assert_eq!(read(&bench.shared, 0), Err(AppError::Locked));
    bench.shared.vault().lock();
    on_lock();
    assert!(status(&bench.shared).is_err());
    assert_eq!(readable(bench.dir.path(), &words), [""; 0]);
    bench.shared.vault().unlock_passphrase(PHRASE).unwrap();
    read(&bench.shared, 1).unwrap();
    bench.confirm();
    let ruth = bench.detail("RUTH ALVAREZ");
    bench.db(|db| records::edit(db, &ruth.id, "email", Some("ruth@example.com"))).unwrap();
    bench.approve(&ruth.id).unwrap();
    bench.shared.vault().lock();
    assert_eq!(readable(bench.dir.path(), &[&words[..], &["ruth@example.com"]].concat()), [""; 0]);
    bench.shared.vault().unlock_passphrase(PHRASE).unwrap();
    let again = bench.detail("RUTH ALVAREZ");
    assert_eq!((again.state.as_str(), value(&again, "email")), ("approved", Some("ruth@example.com")));

    // A page can be moved and removed, and answers of other pages stay.
    let pages: Vec<String> = bench.db(|db| {
        rows(db, "SELECT id FROM scan_page ORDER BY position", [])
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().into())
            .collect()
    });
    bench.db(|db| move_page(db, &pages[0], 1)).unwrap();
    bench.db(records::rebuild).unwrap();
    assert_eq!(bench.list()[0].name, "EDWARD VALE");
    assert_eq!(bench.detail("RUTH ALVAREZ").state, "approved");
    let folder = bench.dir.path().join("vault/scan/files");
    assert_eq!(files_in(&folder), 2);
    fs::write(folder.join("00000000000000000000000000000000"), b"left by a crash").unwrap();
    status(&bench.shared).unwrap();
    assert_eq!(files_in(&folder), 2);
    // Turned by hand, a page is read again that way and no other.
    bench.db(|db| turn(db, &pages[1])).unwrap();
    read(&bench.shared, 1).unwrap();
    let size = bench.db(|db| {
        db.query_row("SELECT width, height FROM scan_page WHERE id = ?1", [&pages[1]], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })
        .unwrap()
    });
    assert_eq!(size, (1100, 1700));

    let file = bench.db(|db| remove_page(db, &pages[1])).unwrap();
    assert_eq!(file.len(), 32);
    discard(&bench.shared).unwrap();
    assert_eq!(files_in(&folder), 0);
}

#[test]
fn pages_can_stay_as_documents_in_the_same_step() {
    let bench = Bench::new();
    let people = [["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St", ""]];
    bench.scan(&[draw(&[table_page("Customers", &people, "Page 1 of 1")], 0.0, false)]);
    bench.confirm();
    bench.db(|db| records::approve_clear(db, 1)).unwrap();
    let done = bench.finish(true, true);
    let documents =
        || bench.db(|db| rows(db, "SELECT name FROM document WHERE deleted_at IS NULL", []).unwrap().len());
    assert_eq!((documents(), bench.customers().len()), (1, 1));
    assert_eq!(readable(bench.dir.path(), &["ALVAREZ"]), [""; 0]);
    bench.db(|db| undo(db, &done.receipt.unwrap().batch)).unwrap();
    assert_eq!((documents(), bench.customers().len()), (0, 0));
}

#[test]
fn refused_files_and_limits() {
    let bench = Bench::new();
    let page = draw(&[vec![(60.0, 60.0, 24.0, "x")]], 0.0, false);
    assert_eq!(bench.db(|db| start(db, false)), invalid("confirmed", Reason::Required));
    assert_eq!(add_one(&bench.shared, 0, "a", Ok(&page)), Err(AppError::NotFound), "not confirmed, no page");
    bench.start();
    assert_eq!(bench.add("ok.png", &page).pages, 1);
    for bad in [&b"not a picture"[..], b"", b"%PDF-1.4 broken", &page[..page.len() / 2]] {
        assert_eq!(bench.add("bad", bad), Added { pages: 0, problem: Some("not_a_page") });
    }
    assert_eq!(status(&bench.shared).unwrap().totals.pages, 1, "the other page stays");
    let many: Vec<Vec<Piece>> = (0..200).map(|_| vec![]).collect();
    assert_eq!(bench.add("many.pdf", &draw(&many, 0.0, true)), Added { pages: 0, problem: Some("too_many") });
    assert!(load(Path::new("/")).is_err() && load(Path::new("/nowhere/x.pdf")).is_err());
    // A page that is in the scan twice is marked.
    bench.add("again.png", &page);
    let text = serde_json::to_string(&status(&bench.shared).unwrap()).unwrap();
    assert_eq!(text.matches("\"twin\":true").count(), 2);
}

#[test]
fn a_record_alone_on_its_line_asks_first() {
    let bench = Bench::new();
    let people = [
        ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St", ""],
        ["FINCH, HAROLD", "01/30/1951", "(555) 555-0107", "9 Oak Ave", ""],
        ["SMITH, ANN", "", "", "", ""],
    ];
    bench.scan(&[draw(&[table_page("Customers", &people, "Page 1 of 1")], 0.0, false)]);
    bench.confirm();
    let ann = bench.detail("ANN SMITH");
    assert_eq!(ann.doubts, [Doubt::Alone]);
    assert!(bench.approve(&ann.id).is_err());
    bench.db(|db| records::settle(db, &ann.id, "record", true)).unwrap();
    bench.approve(&ann.id).unwrap();
    bench.db(|db| records::settle(db, &ann.id, "record", false)).unwrap();
    assert_eq!(bench.detail("ANN SMITH").state, "open", "a changed answer takes the approval back");
}

#[test]
fn a_kept_page_has_protected_numbers_painted_over() {
    let bench = Bench::new();
    bench.scan(&[draw(&[one()], 2.0, false)]);
    bench.finish(true, true);
    let (file, wrapped, size): (String, Vec<u8>, i64) = bench.db(|db| {
        db.query_row("SELECT file, wrapped_key, size FROM document_version", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap()
    });
    let store = bench.shared.vault().workspace().unwrap().1.clone();
    let image = store.read(&file, &wrapped, size as u64, &|| true).unwrap();
    let words = look(&image, &vision::read(&image, 0, false).unwrap()).unwrap().words;
    let text = layout::plain(&words.iter().map(|w| w.t.as_str()).collect::<String>());
    assert!(text.contains("alvarez") && text.contains("04121958"), "{text}");
    for part in ["900123", "3456", "3457", "3458"] {
        assert!(!text.contains(part), "{part} in {text}");
    }
}

#[test]
fn hostile_files_are_refused_and_never_crash() {
    let bench = Bench::new();
    bench.start();
    let huge = "9".repeat(400);
    for size in [huge.as_str(), "1000000000000000000000", "0", "-5", "1 0 R", "0.0001"] {
        let mut pdf = format!(
            "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
             3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 {size} 2]/CropBox[0 0 {size} {size}]>>endobj\n"
        );
        pdf.push_str("trailer<</Root 1 0 R>>\n%%EOF");
        bench.add("hostile.pdf", pdf.as_bytes());
    }
    // A small file that claims to be 60,000 by 60,000 dots.
    let mut png = draw(&[vec![(60.0, 60.0, 24.0, "x")]], 0.0, false);
    png[16..24].copy_from_slice(&[0, 0, 0xEA, 0x60, 0, 0, 0xEA, 0x60]);
    assert_eq!(bench.add("bomb.png", &png).pages, 0);
    let mut seed = 5u32;
    let good = draw(&[vec![(60.0, 60.0, 24.0, "x")]], 0.0, true);
    for _ in 0..60 {
        let mut bad = good.clone();
        for _ in 0..8 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = seed as usize % bad.len();
            bad[at] = (seed >> 24) as u8;
        }
        bench.add("broken.pdf", &bad);
    }
    read(&bench.shared, 0).unwrap();
}

#[test]
fn a_missing_picture_does_not_stop_the_other_pages() {
    let bench = Bench::new();
    bench.start();
    bench.add("a.png", &draw(&[two()], 0.0, false));
    let file: String = bench.db(|db| db.query_row("SELECT file FROM scan_page", [], |r| r.get(0)).unwrap());
    bench.add("b.png", &draw(&[one()], 0.0, false));
    fs::remove_file(bench.dir.path().join("vault/scan/files").join(file)).unwrap();
    read(&bench.shared, 0).unwrap();
    let totals = status(&bench.shared).unwrap().totals;
    assert_eq!((totals.read, totals.unread, totals.found), (1, 1, 3));
}

#[test]
fn a_matching_follows_its_labels_when_a_form_comes_in_another_order() {
    let bench = Bench::new();
    bench.start();
    let words = |rows: &[(f64, &[(f64, &str)])]| layout::tests::page("x", rows).words;
    let put = |id: &str, position: i64, words: Vec<Word>| {
        bench.db(|db| {
            db.execute(
                "INSERT INTO scan_page (id, scan_id, position, name, source_hash, file, wrapped, size, state, words)
                 SELECT ?1, id, ?2, 'p', ?1, ?1, x'', 0, 'read', ?3 FROM scan",
                params![id, position, json(&words).unwrap()],
            )
            .unwrap()
        })
    };
    put(
        "a",
        1,
        words(&[
            (0.1, &[(0.05, "Name: Ann Lee")]),
            (0.13, &[(0.05, "DOB: 04/12/1958")]),
            (0.16, &[(0.05, "Phone: 555-555-0142")]),
        ]),
    );
    put(
        "b",
        2,
        words(&[
            (0.1, &[(0.05, "Name: Bo Finch")]),
            (0.13, &[(0.05, "Phone: 555-555-0143")]),
            (0.16, &[(0.05, "DOB: 01/30/1951")]),
        ]),
    );
    bench.db(records::rebuild).unwrap();
    bench.confirm();
    let bo = bench.detail("Bo Finch");
    assert_eq!(value(&bo, "phone"), Some("555-555-0143"));
    bench.approve(&bo.id).unwrap();
    // Without the first page the labels come in the order of the second one.
    bench.db(|db| remove_page(db, "a")).unwrap();
    bench.db(records::rebuild).unwrap();
    let groups = bench.db(|db| records::groups(db)).unwrap();
    assert_eq!(groups[0].headings, ["Name", "Phone", "DOB"]);
    let bo = bench.detail("Bo Finch");
    assert_eq!((value(&bo, "phone"), value(&bo, "birth_date")), (Some("555-555-0143"), Some("1951-01-30")));
    // A sign that changed in a new reading takes the approval back.
    bench.approve(&bo.id).unwrap();
    bench
        .db(|db| db.execute("UPDATE scan_page SET words = replace(words, '01/30/1951', '0/130/1951')", []))
        .unwrap();
    bench.db(records::rebuild).unwrap();
    let bo = bench.detail("Bo Finch");
    assert_eq!((bo.state.as_str(), value(&bo, "birth_date")), ("open", None));
}
