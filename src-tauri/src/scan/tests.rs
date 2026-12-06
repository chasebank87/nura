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
    records::{Row, customers, live, protected, rows, undo},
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
        // The passphrase check is slow on purpose and reads nothing, so other tests read while it runs.
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create(PHRASE).unwrap();
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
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
        self.db(|db| start(db, true, Mode::Add)).unwrap();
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
    assert_eq!(bench.db(|db| start(db, false, Mode::Add)), invalid("confirmed", Reason::Required));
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

// Fill in missing info. Every person here is invented.

use super::fill::{self, Entry, Kind, Plan};

impl Bench {
    /// Starts a fill scan, adds the files and reads them.
    pub fn fill(&self, files: &[Vec<u8>]) {
        self.db(|db| start(db, true, Mode::Fill)).unwrap();
        for file in files {
            self.add("printout", file);
        }
        read(&self.shared, 0).unwrap();
    }

    pub fn review(&self) -> Plan {
        self.db(|db| {
            fill::refresh(db)?;
            fill::plan(db)
        })
        .unwrap()
    }

    pub fn fill_decide(&self, id: &str, target: Option<&str>, state: &str, used: &[&str]) -> Result<()> {
        let used: Vec<String> = used.iter().map(|f| (*f).to_owned()).collect();
        // The review shows the customer as they are now.
        self.db(|db| {
            let seen = target.and_then(|t| live(db, "customer", t).ok()).and_then(|r| r["version"].as_i64());
            fill::decide(db, id, target, state, &used, seen)
        })
    }

    pub fn apply(&self, expected: usize) -> Result<Outcome> {
        let choice = Choice { status: "lead".into(), keep: false, finish: false };
        super::commands::fill_apply(&self.shared, 0, expected, &choice)
    }

    pub fn customer(&self, row: Row) -> String {
        self.db(|db| customers::save(db, None, row, None, None)).unwrap().id.unwrap()
    }

    pub fn row(&self, id: &str) -> Row {
        self.db(|db| live(db, "customer", id)).unwrap()
    }
}

fn entry<'a>(plan: &'a Plan, paper: &str) -> &'a Entry {
    plan.entries.iter().find(|e| e.paper_name == paper).unwrap_or_else(|| panic!("{paper} in {plan:#?}"))
}

fn filled(entry: &Entry) -> Vec<(&str, &str)> {
    let mut out: Vec<(&str, &str)> = entry
        .fills
        .iter()
        .filter(|f| f.ready())
        .map(|f| (f.field, f.value.as_deref().unwrap_or("")))
        .collect();
    out.sort_unstable();
    out
}

fn differ(entry: &Entry) -> Vec<&str> {
    entry.differences.iter().map(|d| d.field).collect()
}

/// Says that every marked value with a reading is right. How sure Vision is, and where it sees a word cross a
/// column line, differs between macOS versions, and these tests are about filling.
fn settle_fill(bench: &Bench) {
    for record in bench.list() {
        let detail = bench.db(|db| records::detail(db, &record.id)).unwrap();
        for read in detail.reads.iter().filter(|r| r.open() && r.value.is_some()) {
            bench.db(|db| records::settle(db, &record.id, read.field, true)).unwrap();
        }
    }
}

/// Makes one printed value smudged, as if the reader wasn't sure of it. `column` counts from 0.
fn smudge(bench: &Bench, like: &str, column: usize, field: &str) {
    bench.db(|db| {
        let (id, cells, checked): (String, String, String) = db
            .query_row(
                "SELECT id, cells, checked FROM scan_record WHERE cells LIKE ?1",
                [format!("%{like}%")],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        let mut cells: Vec<layout::Cell> = serde_json::from_str(&cells).unwrap();
        cells[column].sure = 0.3;
        let mut checked: Vec<String> = serde_json::from_str(&checked).unwrap();
        checked.retain(|c| c != field);
        db.execute(
            "UPDATE scan_record SET cells = ?2, checked = ?3 WHERE id = ?1",
            params![id, json(&cells).unwrap(), json(&checked).unwrap()],
        )
        .unwrap();
    });
}

fn page_of(people: &[[&'static str; 5]]) -> Vec<u8> {
    draw(&[table_page("Example Agency Customers", people, "Page 1 of 1")], 0.0, false)
}

#[test]
fn fill_mode_is_one_scan_at_a_time() {
    let bench = Bench::new();
    // A scan with no pages yet becomes the kind the user asks for, so an empty one left open never blocks the way.
    bench.start();
    bench.db(|db| start(db, true, Mode::Fill)).unwrap();
    assert_eq!(status(&bench.shared).unwrap().mode, Some(Mode::Fill));
    discard(&bench.shared).unwrap();
    bench.start();
    bench.add("printout", &printout());
    assert_eq!(bench.db(|db| start(db, true, Mode::Fill)), Err(AppError::Conflict));
    assert_eq!(status(&bench.shared).unwrap().mode, Some(Mode::Add));
    discard(&bench.shared).unwrap();
    assert_eq!(status(&bench.shared).unwrap().mode, None);
    bench.db(|db| start(db, true, Mode::Fill)).unwrap();
    bench.db(|db| start(db, true, Mode::Fill)).unwrap();
    assert_eq!(status(&bench.shared).unwrap().mode, Some(Mode::Fill));
    bench.add("printout", &printout());
    assert_eq!(bench.db(|db| start(db, true, Mode::Add)), Err(AppError::Conflict));
    assert_eq!(Mode::parse(Some("other")), invalid("mode", Reason::NotAllowed));
    discard(&bench.shared).unwrap();
    bench.start();
    assert_eq!(
        bench.db(|db| fill::plan(db)).unwrap_err(),
        AppError::Invalid { field: "mode", reason: Reason::NotAllowed }
    );
}

#[test]
fn add_commands_refuse_a_fill_scan() {
    let bench = Bench::new();
    bench.fill(&[page_of(&[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St", ""]])]);
    bench.confirm();
    let ruth = bench.detail("RUTH ALVAREZ");
    let refused = invalid("mode", Reason::NotAllowed);
    assert_eq!(bench.approve(&ruth.id), refused);
    assert_eq!(bench.db(|db| records::approve_clear(db, 1)), refused);
    let choice = Choice { status: "lead".into(), keep: false, finish: true };
    assert_eq!(
        finish(&bench.shared, 0, &choice).unwrap_err(),
        AppError::Invalid { field: "mode", reason: Reason::NotAllowed }
    );
    assert!(bench.customers().is_empty());
    discard(&bench.shared).unwrap();
    bench.start();
}

#[test]
fn fill_classifies_people_on_a_printout() {
    let bench = Bench::new();
    let ruth = bench.customer(row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12" });
    bench.customer(row! { "name" => "Joan Park" });
    let harold = bench.customer(row! { "name" => "Harold Finch", "phone" => "555-555-0107" });
    bench.customer(row! { "name" => "Harold Finch", "phone" => "555-555-0199" });
    bench.customer(row! { "name" => "Flora Moss", "birth_date" => "1952-02-05", "phone" => "555-555-0111" });
    let gone = bench.customer(row! { "name" => "Edward Vale", "birth_date" => "1950-02-03" });
    bench.db(|db| customers::delete(db, &gone)).unwrap();
    bench.fill(&[page_of(&[
        ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040", ""],
        ["PARK, JOAN", "07/04/1949", "(555) 555-0120", "77 Birch Rd", ""],
        ["FINCH, HAROLD", "01/30/1951", "(555) 555-0107", "9 Oak Ave", ""],
        ["MOSS, FLORA", "02/04/1952", "(555) 555-0111", "4 Pine Ct", ""],
        ["VALE, EDWARD", "02/03/1950", "(555) 555-0110", "3 Pine Ct", ""],
        ["TRAN, GUS", "05/05/1960", "(555) 555-0150", "5 Ash Ln", ""],
    ])]);
    bench.confirm();
    settle_fill(&bench);
    let plan = bench.review();
    let kinds: Vec<(&str, Kind)> = plan.entries.iter().map(|e| (e.paper_name.as_str(), e.kind)).collect();
    assert_eq!(
        kinds,
        [
            ("RUTH ALVAREZ", Kind::Ready),
            ("JOAN PARK", Kind::Question),
            ("HAROLD FINCH", Kind::Question),
            ("FLORA MOSS", Kind::Question),
            ("EDWARD VALE", Kind::NotInNura),
            ("GUS TRAN", Kind::NotInNura),
        ]
    );
    assert_eq!(entry(&plan, "RUTH ALVAREZ").customer.as_ref().unwrap().id, ruth);
    // Owner decision 3: another Harold Finch could be this row too, so it is asked, with the one whose phone
    // agrees first.
    assert_eq!(entry(&plan, "HAROLD FINCH").candidates[0].id, harold);
    assert!(entry(&plan, "JOAN PARK").candidates[0].agree.is_empty(), "only the name");
    let flora = &entry(&plan, "FLORA MOSS").candidates[0];
    assert_eq!(
        (flora.agree.clone(), flora.differ.clone()),
        (vec![fill::Detail::Phone], vec![fill::Detail::BirthDate])
    );
    assert_eq!(plan.summary.skipped.not_in_nura, 2);
    assert_eq!(plan.summary.questions, 3);
}

#[test]
fn fill_matches_on_a_medicare_id_without_keeping_it() {
    let bench = Bench::new();
    let sealer = bench.shared.vault().sealer().unwrap();
    let nina = bench.customer(row! { "name" => "Nina Cole" });
    let omar = bench.customer(row! { "name" => "Omar Diaz" });
    bench
        .db(|db| protected::save(db, &sealer, &nina, protected::Field::MedicareId, Some("1EG4-TE5-MK73")))
        .unwrap();
    bench
        .db(|db| protected::save(db, &sealer, &omar, protected::Field::MedicareId, Some("2EG4-TE5-MK73")))
        .unwrap();
    let head = ["Name", "DOB", "Phone", "Address", "MBI"];
    let mut page: Vec<Piece> = vec![(600.0, 60.0, 30.0, "Example Agency Customers")];
    page.extend(XS.iter().zip(head).map(|(x, t)| (*x, 170.0, 24.0, t)));
    // Omar's ID is printed with one character wrong, so it is nobody's.
    for (i, person) in [
        ["COLE, NINA", "03/03/1955", "(555) 555-0160", "6 Ash Ln, Mason OH 45040", "1EG4-TE5-MK73"],
        ["DIAZ, OMAR", "04/04/1956", "(555) 555-0161", "7 Ash Ln, Mason OH 45040", "2EG4-TE5-MK74"],
    ]
    .iter()
    .enumerate()
    {
        page.extend(row_at(250.0 + 80.0 * i as f64, *person));
    }
    let picture = draw(&[page], 0.0, false);
    bench.fill(&[picture]);
    bench.confirm();
    settle_fill(&bench);
    let plan = bench.review();
    let found = entry(&plan, "NINA COLE");
    assert_eq!(
        (found.kind, found.customer.as_ref().map(|c| c.id.as_str())),
        (Kind::Ready, Some(nina.as_str()))
    );
    assert_eq!(found.how, Some(fill::How::Auto));
    assert_eq!(entry(&plan, "OMAR DIAZ").kind, Kind::Question);
    // The plan names the detail, never the ID, its last four or its tag.
    let shown = serde_json::to_string(&plan).unwrap();
    let tag: String = bench.db(|db| db.query_row("SELECT tags FROM scan_page", [], |r| r.get(0)).unwrap());
    let tag = tag.split("\"tag\":\"").nth(1).unwrap()[..64].to_owned();
    assert!(
        !shown.contains("MK73")
            && !shown.contains("1EG4")
            && !shown.contains(&tag)
            && shown.contains("medicare_id")
    );
    // No scan table keeps the ID or any four characters of it.
    let id = "1EG4TE5MK73";
    let runs: Vec<String> = (0..=id.len() - 4).map(|i| id[i..i + 4].to_owned()).collect();
    let stored: Vec<String> = bench.db(|db| {
        rows(
            db,
            "SELECT coalesce(words, '[]') AS kept FROM scan_page UNION ALL SELECT coalesce(tags, '[]') FROM scan_page
             UNION ALL SELECT cells FROM scan_record",
            [],
        )
        .unwrap()
        .iter()
        .flat_map(|r| texts(&serde_json::from_str(r["kept"].as_str().unwrap()).unwrap()))
        .collect()
    });
    let plain: Vec<String> = stored.iter().map(|t| t.replace(['-', ' '], "").to_uppercase()).collect();
    assert!(plain.iter().all(|t| runs.iter().all(|r| !t.contains(r.as_str()))), "{stored:?}");
    let tags: i64 = bench.db(|db| {
        db.query_row("SELECT count(*) FROM scan_page WHERE tags LIKE '%tag%'", [], |r| r.get(0)).unwrap()
    });
    assert_eq!(tags, 1);
    discard(&bench.shared).unwrap();
    let left: i64 = bench.db(|db| db.query_row("SELECT count(*) FROM scan_page", [], |r| r.get(0)).unwrap());
    assert_eq!(left, 0, "the tags go with the scan");
}

#[test]
fn add_mode_stores_no_tags() {
    let bench = Bench::new();
    bench.scan(&[draw(&[one()], 0.0, false)]);
    let tags: i64 = bench.db(|db| {
        db.query_row("SELECT count(*) FROM scan_page WHERE tags IS NOT NULL", [], |r| r.get(0)).unwrap()
    });
    assert_eq!(tags, 0);
}

#[test]
fn fill_plan_fills_blanks_and_lists_differences() {
    let bench = Bench::new();
    let ruth = bench
        .customer(row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "phone" => "555-010-0100" });
    let harold = bench
        .customer(row! { "name" => "Harold Finch", "birth_date" => "1951-01-30", "address" => "9 Oak Ave" });
    bench.db(|db| db.execute("UPDATE customer SET zip = 'N/A' WHERE id = ?1", [&harold])).unwrap();
    bench.customer(row! {
        "name" => "Flora Moss", "birth_date" => "1952-02-04", "phone" => "(555) 555-0111",
        "address" => "4 Pine Ct, Mason OH 45040", "zip" => "45040", "county_fips" => "39165",
    });
    bench.fill(&[page_of(&[
        ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040", ""],
        ["FINCH, HAROLD", "01/30/1951", "(555) 555-0107", "9 Oak Ave, Hamilton OH 45011", ""],
        ["MOSS, FLORA", "02/04/1952", "(555) 555-0111", "4 Pine Ct, Mason OH 45040", ""],
    ])]);
    bench.confirm();
    settle_fill(&bench);
    let plan = bench.review();
    let found = entry(&plan, "RUTH ALVAREZ");
    assert_eq!(found.kind, Kind::Ready);
    assert_eq!(
        filled(found),
        [("address", "12 Elm St, Mason OH 45040"), ("county_fips", "39165"), ("zip", "45040")]
    );
    let zip = found.fills.iter().find(|f| f.field == "zip").unwrap();
    assert_eq!(zip.from, fill::From::Address);
    assert_eq!(
        found.fills.iter().find(|f| f.field == "county_fips").unwrap().shown.as_deref(),
        Some("Warren County, OH")
    );
    assert_eq!(differ(found), ["phone"]);
    let harold_entry = entry(&plan, "HAROLD FINCH");
    assert_eq!(harold_entry.kind, Kind::Ready);
    assert_eq!(filled(harold_entry), [("phone", "(555) 555-0107")]);
    assert_eq!(
        differ(harold_entry),
        ["zip"],
        "N/A is a value, so the paper's ZIP is a difference. The address only adds the town"
    );
    assert_eq!(entry(&plan, "FLORA MOSS").kind, Kind::Nothing);
    assert_eq!(plan.summary.customers, 2);
    assert_eq!(plan.summary.nothing, 1);

    // Harold's phone is a blank, so he is ready too. Taking Ruth's phone from paper is her choice alone.
    assert_eq!(
        bench.fill_decide(&found.id, Some(&ruth), "approved", &["status"]),
        invalid("fields", Reason::NotAllowed)
    );
    assert_eq!(
        bench.fill_decide(&found.id, Some(&ruth), "approved", &["email"]),
        invalid("fields", Reason::NotAllowed)
    );
    assert_eq!(
        bench.fill_decide(&found.id, Some(&harold), "approved", &[]),
        invalid("target", Reason::NotAllowed)
    );
    bench.fill_decide(&found.id, Some(&ruth), "approved", &["phone"]).unwrap();
    let plan = bench.review();
    let found = entry(&plan, "RUTH ALVAREZ");
    assert!(found.differences[0].used);
    let fields: Vec<String> = bench.db(|db| records::one(db, &found.id)).unwrap().fields;
    assert_eq!(fields, ["zip", "address", "phone"]);
    let by: Vec<(&str, usize)> = plan.summary.by_field.clone();
    assert!(
        by.contains(&("phone", 2)) && by.contains(&("zip", 1)) && by.contains(&("county_fips", 1)),
        "{by:?}"
    );
}

#[test]
fn fill_asks_again_when_a_customer_changed_or_went_to_trash() {
    let bench = Bench::new();
    let ruth = bench.customer(row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12" });
    let flora = bench.customer(row! { "name" => "Flora Moss", "birth_date" => "1952-02-04" });
    bench.fill(&[page_of(&[
        ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040", ""],
        ["MOSS, FLORA", "02/04/1952", "(555) 555-0111", "4 Pine Ct, Mason OH 45040", ""],
    ])]);
    bench.confirm();
    settle_fill(&bench);
    let plan = bench.review();
    assert_eq!(plan.summary.customers, 2);
    let (ruth_row, flora_row) =
        (entry(&plan, "RUTH ALVAREZ").id.clone(), entry(&plan, "FLORA MOSS").id.clone());
    bench
        .db(|db| customers::save(db, Some(ruth.clone()), row! { "phone" => "555-555-0142" }, None, None))
        .unwrap();
    let plan = bench.review();
    let changed = entry(&plan, "RUTH ALVAREZ");
    assert_eq!(changed.kind, Kind::Changed);
    assert!(!filled(changed).iter().any(|(f, _)| *f == "phone"), "the phone was filled meanwhile");
    assert_eq!(plan.summary.customers, 1);
    bench.fill_decide(&ruth_row, Some(&ruth), "approved", &[]).unwrap();
    assert_eq!(entry(&bench.review(), "RUTH ALVAREZ").kind, Kind::Ready);

    bench.db(|db| customers::delete(db, &flora)).unwrap();
    let plan = bench.review();
    let gone = entry(&plan, "FLORA MOSS");
    assert_eq!((gone.kind, gone.customer.as_ref().unwrap().name.as_str()), (Kind::Gone, "Flora Moss"));
    assert_eq!(
        bench.fill_decide(&flora_row, Some(&flora), "approved", &[]),
        invalid("target", Reason::NotAllowed)
    );
    bench.fill_decide(&flora_row, None, "skipped", &[]).unwrap();
    assert_eq!(bench.review().summary.skipped.by_you, 1);
}

#[test]
fn fill_merges_two_rows_for_one_customer() {
    let bench = Bench::new();
    let ruth = bench.customer(row! { "name" => "Ruth Alvarez", "phone" => "555-555-0142" });
    bench.fill(&[page_of(&[
        ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040", ""],
        ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Lebanon OH 45036", ""],
    ])]);
    bench.confirm();
    settle_fill(&bench);
    let plan = bench.review();
    let ready: Vec<&Entry> = plan.entries.iter().filter(|e| e.kind == Kind::Ready).collect();
    assert_eq!(ready.len(), 1, "{plan:#?}");
    let both = ready[0];
    assert_eq!(both.rows.len(), 1);
    assert_eq!(filled(both), [("birth_date", "1958-04-12")]);
    let fields: Vec<&str> = both.conflicts.iter().map(|c| c.field).collect();
    assert_eq!(fields, ["zip", "address"]);
    // The second row's ZIP and address, chosen there.
    let second = both.rows[0].clone();
    bench.fill_decide(&second, Some(&ruth), "approved", &["zip", "address"]).unwrap();
    let plan = bench.review();
    assert_eq!(plan.summary.customers, 1);
    let done = bench.apply(1).unwrap();
    assert!(done.receipt.is_some());
    let row = bench.row(&ruth);
    assert_eq!(
        (
            row["zip"].as_str(),
            row["address"].as_str(),
            row["birth_date"].as_str(),
            row["county_fips"].as_str()
        ),
        (Some("45036"), Some("12 Elm St, Lebanon OH 45036"), Some("1958-04-12"), fill::county_for("45036"))
    );
}

#[test]
fn fill_checks_and_clears_marked_values() {
    let bench = Bench::new();
    let ruth = bench.customer(
        row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "phone" => "(555) 555-0142" },
    );
    bench.fill(&[page_of(&[[
        "ALVAREZ, RUTH",
        "04/12/1958",
        "(555) 555-0142",
        "12 Elm St, Mason OH 45040",
        "",
    ]])]);
    bench.confirm();
    settle_fill(&bench);
    // The address was smudged: the reader wasn't sure of it.
    smudge(&bench, "ALVAREZ", 3, "address");
    let plan = bench.review();
    let found = entry(&plan, "RUTH ALVAREZ");
    assert_eq!(found.kind, Kind::Check);
    assert_eq!(plan.summary.checks, 2, "the address and the ZIP in it");
    assert_eq!(plan.summary.customers, 0);
    bench.db(|db| records::settle(db, &found.id, "address", true)).unwrap();
    let plan = bench.review();
    let found = entry(&plan, "RUTH ALVAREZ");
    assert_eq!(found.kind, Kind::Ready);
    assert_eq!(
        filled(found),
        [("address", "12 Elm St, Mason OH 45040"), ("county_fips", "39165"), ("zip", "45040")]
    );
    // Left empty, the address fills nothing, and neither does the ZIP in it.
    bench.db(|db| records::edit(db, &found.id, "address", Some(""))).unwrap();
    let plan = bench.review();
    let found = entry(&plan, "RUTH ALVAREZ");
    assert!(filled(found).is_empty() && found.kind == Kind::Nothing, "{found:#?}");
    assert_eq!(bench.row(&ruth)["zip"], serde_json::Value::Null);
}

#[test]
fn fill_review_is_idempotent() {
    let bench = Bench::new();
    bench.customer(row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12" });
    bench.customer(row! { "name" => "Joan Park" });
    bench.fill(&[page_of(&[
        ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040", ""],
        ["PARK, JOAN", "07/04/1949", "(555) 555-0120", "77 Birch Rd", ""],
    ])]);
    bench.confirm();
    settle_fill(&bench);
    let dump = || {
        bench.db(|db| {
            serde_json::to_string(&rows(db, "SELECT * FROM scan_record ORDER BY id", []).unwrap()).unwrap()
        })
    };
    bench.review();
    let once = dump();
    bench.review();
    assert_eq!(dump(), once);
}

#[test]
fn fill_mode_ignores_policy_columns() {
    let bench = Bench::new();
    let ruth = bench.customer(row! { "name" => "Ruth Alvarez", "phone" => "555-555-0142" });
    let head = ["Name", "Phone", "Zip", "Policy Number", "Notes"];
    let mut page: Vec<Piece> = vec![(600.0, 60.0, 30.0, "Example Agency Customers")];
    page.extend(XS.iter().zip(head).map(|(x, t)| (*x, 170.0, 24.0, t)));
    page.extend(row_at(250.0, ["ALVAREZ, RUTH", "(555) 555-0142", "45040", "H1234567", ""]));
    page.extend(row_at(330.0, ["FINCH, HAROLD", "(555) 555-0107", "45011", "H7654321", ""]));
    bench.fill(&[draw(&[page], 0.0, false)]);
    let group = bench.db(|db| records::groups(db)).unwrap().remove(0);
    let mapping: Vec<Option<String>> = ["name", "phone", "zip", "policy_number"]
        .iter()
        .map(|f| Some((*f).to_owned()))
        .chain([None])
        .collect();
    bench.db(|db| records::matched(db, &group.signature, &mapping, None)).unwrap();
    settle_fill(&bench);
    let plan = bench.review();
    let found = entry(&plan, "RUTH ALVAREZ");
    assert_eq!(filled(found), [("county_fips", "39165"), ("zip", "45040")]);
    assert_eq!(plan.summary.customers, 1);
    bench.apply(1).unwrap();
    let policies: i64 = bench.db(|db| db.query_row("SELECT count(*) FROM policy", [], |r| r.get(0)).unwrap());
    assert_eq!((policies, bench.row(&ruth)["zip"].as_str()), (0, Some("45040")));
}

/// Customers that were imported without ZIPs, and the printed lists that have them.
fn customers_without_zips(bench: &Bench) -> Vec<String> {
    let text = "Name,Birth Date,Phone,Address\n\
        Ruth Alvarez,1958-04-12,555-555-0142,12 Elm St\n\
        Harold Finch,1951-01-30,555-555-0107,9 Oak Ave\n\
        Flora Moss,1952-02-04,555-555-0111,4 Pine Ct\n";
    let headers: Vec<String> = text.lines().next().unwrap().split(',').map(str::to_owned).collect();
    bench.db(|db| crate::records::csv::import(db, text, crate::records::csv::guess(&headers), &[])).unwrap();
    let people = bench.customers();
    assert!(people.iter().all(|p| p["zip"].is_null()));
    ["Flora Moss", "Harold Finch", "Ruth Alvarez"]
        .iter()
        .map(|n| people.iter().find(|p| p["name"] == *n).unwrap()["id"].as_str().unwrap().to_owned())
        .collect()
}

const LIST: [[&str; 5]; 3] = [
    ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040", ""],
    ["FINCH, HAROLD", "01/30/1951", "(555) 555-0107", "9 Oak Ave, Hamilton OH 45011", ""],
    ["MOSS, FLORA", "02/04/1952", "(555) 555-0111", "4 Pine Ct, Mason OH 45040", ""],
];

#[test]
fn fill_applies_in_one_batch_and_undoes() {
    let bench = Bench::new();
    let ids = customers_without_zips(&bench);
    let before: Vec<Row> = ids.iter().map(|id| bench.row(id)).collect();
    bench.fill(&[page_of(&LIST)]);
    bench.confirm();
    settle_fill(&bench);
    let plan = bench.review();
    assert_eq!(plan.summary.customers, 3);
    let done = bench.apply(3).unwrap();
    let receipt = done.receipt.unwrap();
    for (id, was) in ids.iter().zip(&before) {
        let now = bench.row(id);
        let zip = now["zip"].as_str().unwrap();
        assert_eq!(now["county_fips"].as_str(), fill::county_for(zip));
        for (field, value) in was {
            if !matches!(field.as_str(), "zip" | "county_fips" | "version" | "updated_at" | "review") {
                assert_eq!(&now[field], value, "{field} of {}", was["name"]);
            }
        }
    }
    let labels: Vec<String> = bench.db(|db| {
        rows(db, "SELECT DISTINCT label FROM change WHERE batch = ?1", [&receipt.batch])
            .unwrap()
            .iter()
            .map(|r| r["label"].as_str().unwrap().to_owned())
            .collect()
    });
    assert_eq!(labels, ["Fill in missing info"]);
    let history = bench
        .db(|db| serde_json::to_string(&crate::records::timeline::timeline(db, &ids[2]).unwrap()).unwrap());
    assert!(
        history.contains("\"title\":\"Fill in missing info\"")
            && history.contains("\"detail\":\"Changed county, ZIP\""),
        "{history}"
    );

    bench.db(|db| undo(db, &receipt.batch)).unwrap();
    for (id, was) in ids.iter().zip(&before) {
        assert_eq!(bench.row(id)["zip"], was["zip"]);
    }
    let plan = bench.review();
    assert_eq!(plan.summary.customers, 3, "an undone fill can be applied again");
    bench.apply(3).unwrap();
    assert_eq!(bench.row(&ids[2])["zip"], "45040");
}

#[test]
fn fill_apply_asks_again_after_a_change() {
    let bench = Bench::new();
    let ids = customers_without_zips(&bench);
    bench.fill(&[page_of(&LIST)]);
    bench.confirm();
    settle_fill(&bench);
    assert_eq!(bench.review().summary.customers, 3);
    bench
        .db(|db| customers::save(db, Some(ids[0].clone()), row! { "notes" => "Called" }, None, None))
        .unwrap();
    bench.db(|db| customers::delete(db, &ids[1])).unwrap();
    let held = bench.apply(3).unwrap();
    assert!(held.reopened == 2 && held.receipt.is_none(), "{held:?}");
    assert!(bench.row(&ids[2])["zip"].is_null(), "nothing was filled");
    let plan = bench.review();
    let kinds: Vec<Kind> = plan.entries.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, [Kind::Ready, Kind::Gone, Kind::Changed]);
    assert_eq!(plan.summary.customers, 1);
}

#[test]
fn fill_apply_refuses_a_stale_count() {
    let bench = Bench::new();
    let ids = customers_without_zips(&bench);
    bench.fill(&[page_of(&LIST)]);
    bench.confirm();
    settle_fill(&bench);
    assert_eq!(bench.review().summary.customers, 3);
    assert_eq!(bench.apply(2).unwrap_err(), AppError::Conflict);
    assert!(ids.iter().all(|id| bench.row(id)["zip"].is_null()));
}

#[test]
fn fill_apply_stops_at_a_lock() {
    let bench = Bench::new();
    let ids = customers_without_zips(&bench);
    bench.fill(&[page_of(&LIST)]);
    bench.confirm();
    settle_fill(&bench);
    assert_eq!(bench.review().summary.customers, 3);
    bench.shared.epoch.store(1, Ordering::SeqCst);
    let choice = Choice { status: "lead".into(), keep: false, finish: true };
    assert_eq!(super::commands::fill_apply(&bench.shared, 0, 3, &choice).unwrap_err(), AppError::Locked);
    assert!(ids.iter().all(|id| bench.row(id)["zip"].is_null()));
    assert_eq!(bench.review().summary.customers, 3, "the scan is still there");
}

/// The motivating case: customers came in without ZIPs, and a printed list of them has the ZIPs.
#[test]
fn imported_customers_get_their_zips_from_a_printed_list() {
    let bench = Bench::new();
    let sealer = bench.shared.vault().sealer().unwrap();
    let text = "Name,Birth Date,Phone,Address\n\
        Ruth Alvarez,1958-04-12,555-555-0142,12 Elm St\n\
        Harold Finch,1951-01-30,555-555-0107,9 Oak Ave\n\
        Harold Finch,1980-05-05,555-555-0199,40 Lake Dr\n\
        Joan Park,1949-07-04,555-555-0120,77 Birch Rd\n\
        Joan Park,1975-03-03,555-555-0120,77 Birch Rd\n\
        Edward Vale,,,\n\
        Flora Moss,1952-02-04,555-555-0111,4 Pine Ct\n\
        Milo Reyes,1961-06-06,555-555-0130,81 Ash Ln\n\
        Nina Cole,,,\n\
        Ivy Chen,1966-01-01,555-555-0140,2 Fir Way\n";
    let headers: Vec<String> = text.lines().next().unwrap().split(',').map(str::to_owned).collect();
    // Two Harolds and two Joans share a name, so the import holds them as likely duplicates until asked.
    let also: Vec<usize> = (2..=11).collect();
    bench
        .db(|db| crate::records::csv::import(db, text, crate::records::csv::guess(&headers), &also))
        .unwrap();
    let people = bench.customers();
    assert_eq!(people.len(), 10);
    assert!(people.iter().all(|p| p["zip"].is_null()));
    let id = |name: &str, born: Option<&str>| -> String {
        people.iter().find(|p| p["name"] == name && born.is_none_or(|b| p["birth_date"] == b)).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let nina = id("Nina Cole", None);
    bench
        .db(|db| protected::save(db, &sealer, &nina, protected::Field::MedicareId, Some("1EG4-TE5-MK73")))
        .unwrap();
    let before: Vec<Row> = bench.customers();

    let head = ["Name", "DOB", "Phone", "Address", "MBI"];
    let sheet = |rows: &[[&'static str; 5]], foot: &'static str| {
        let mut page: Vec<Piece> = vec![(600.0, 60.0, 30.0, "Example Agency Customers")];
        page.extend(XS.iter().zip(head).map(|(x, t)| (*x, 170.0, 24.0, t)));
        for (i, person) in rows.iter().enumerate() {
            page.extend(row_at(250.0 + 80.0 * i as f64, *person));
        }
        page.push((780.0, 1050.0, 18.0, foot));
        page
    };
    let first = sheet(
        &[
            ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040", ""],
            ["FINCH, HAROLD", "01/30/1951", "(555) 555-0107", "9 Oak Ave, Hamilton OH 45011", ""],
            ["PARK, JOAN", "", "(555) 555-0120", "", ""],
            ["VALE, EDWARD", "02/03/1950", "(555) 555-0110", "3 Pine Ct, Mason OH 45040", ""],
            ["TRAN, GUS", "05/05/1960", "(555) 555-0150", "5 Ash Ln, Mason OH 45040", ""],
            ["MOSS, FLORA", "02/04/1952", "(555) 555-0111", "4 Pine Ct, Mason OH 45040", ""],
            ["REYES, MILO", "06/06/1961", "(555) 555-0130", "81 Ash Ln, Lebanon OH 45036", ""],
            ["COLE, NINA", "03/03/1955", "(555) 555-0160", "6 Ash Ln, Mason OH 45040", "1EG4-TE5-MK73"],
        ],
        "Page 1 of 2",
    );
    let second = sheet(
        &[
            ["MOSS, FLORA", "02/04/1952", "(555) 555-0111", "4 Pine Ct, Mason OH 45040", ""],
            ["CHEN, IVY", "01/01/1966", "(555) 555-0140", "2 Fir Way, Mason OH 45040", ""],
        ],
        "Page 2 of 2",
    );
    bench.fill(&[draw(&[first], 0.0, false), draw(&[second], 1.5, false)]);
    bench.confirm();
    settle_fill(&bench);
    // Milo's ZIP is smudged on paper.
    smudge(&bench, "REYES", 3, "address");

    let plan = bench.review();
    let kinds: Vec<(&str, Kind)> = plan.entries.iter().map(|e| (e.paper_name.as_str(), e.kind)).collect();
    assert_eq!(
        kinds,
        [
            ("RUTH ALVAREZ", Kind::Ready),
            ("HAROLD FINCH", Kind::Ready),
            ("JOAN PARK", Kind::Question),
            ("EDWARD VALE", Kind::Question),
            ("GUS TRAN", Kind::NotInNura),
            ("FLORA MOSS", Kind::Ready),
            ("MILO REYES", Kind::Check),
            ("NINA COLE", Kind::Ready),
            ("IVY CHEN", Kind::Ready),
        ],
        "Flora's second row is part of her first"
    );
    let s = &plan.summary;
    assert_eq!((s.customers, s.questions, s.checks, s.skipped.not_in_nura), (5, 2, 1, 1));
    assert_eq!(entry(&plan, "JOAN PARK").candidates.len(), 2);
    assert_eq!(entry(&plan, "FLORA MOSS").rows.len(), 1);
    assert_eq!(
        entry(&plan, "HAROLD FINCH").customer.as_ref().unwrap().id,
        id("Harold Finch", Some("1951-01-30"))
    );
    // The printed address only adds the town to the street in Nura. That is no difference, and never changes.
    assert!(differ(entry(&plan, "RUTH ALVAREZ")).is_empty());

    // The questions, and the smudged ZIP.
    let joan = entry(&plan, "JOAN PARK");
    let edward = entry(&plan, "EDWARD VALE");
    bench.fill_decide(&edward.id, Some(&edward.candidates[0].id), "approved", &[]).unwrap();
    bench.fill_decide(&joan.id, None, "skipped", &[]).unwrap();
    let milo = entry(&plan, "MILO REYES").id.clone();
    bench.db(|db| records::settle(db, &milo, "address", true)).unwrap();
    let plan = bench.review();
    assert_eq!((plan.summary.customers, plan.summary.questions, plan.summary.checks), (7, 0, 0));
    let done = bench.apply(7).unwrap();
    let receipt = done.receipt.unwrap();

    let zip = |name: &str, born: Option<&str>| bench.row(&id(name, born))["zip"].as_str().map(str::to_owned);
    assert_eq!(zip("Ruth Alvarez", None).as_deref(), Some("45040"));
    assert_eq!(zip("Harold Finch", Some("1951-01-30")).as_deref(), Some("45011"));
    assert_eq!(zip("Harold Finch", Some("1980-05-05")), None);
    assert_eq!(zip("Edward Vale", None).as_deref(), Some("45040"));
    assert_eq!(zip("Flora Moss", None).as_deref(), Some("45040"));
    assert_eq!(zip("Milo Reyes", None).as_deref(), Some("45036"));
    assert_eq!(zip("Nina Cole", None).as_deref(), Some("45040"));
    assert_eq!(zip("Ivy Chen", None).as_deref(), Some("45040"));
    assert_eq!(zip("Joan Park", Some("1949-07-04")), None);
    for was in &before {
        let now = bench.row(was["id"].as_str().unwrap());
        let zip = now["zip"].as_str();
        assert_eq!(now["county_fips"].as_str(), zip.and_then(fill::county_for), "{}", was["name"]);
        for (field, value) in was {
            let blank_before = fill::blank(value);
            let allowed =
                matches!(field.as_str(), "zip" | "county_fips" | "version" | "updated_at" | "review")
                    || (blank_before && fill::FILLABLE.contains(&field.as_str()));
            if !allowed {
                assert_eq!(&now[field], value, "{field} of {}", was["name"]);
            }
        }
    }
    let ruth = id("Ruth Alvarez", None);
    let history = bench
        .db(|db| serde_json::to_string(&crate::records::timeline::timeline(db, &ruth).unwrap()).unwrap());
    assert!(
        history.contains("Fill in missing info") && history.contains("\"detail\":\"Changed county, ZIP\""),
        "{history}"
    );
    let edward_now = bench.row(&id("Edward Vale", None));
    assert_eq!(
        (edward_now["birth_date"].as_str(), edward_now["phone"].as_str()),
        (Some("1950-02-03"), Some("(555) 555-0110")),
        "the blanks of a confirmed person fill"
    );

    bench.db(|db| undo(db, &receipt.batch)).unwrap();
    for was in &before {
        let now = bench.row(was["id"].as_str().unwrap());
        assert!(now["zip"].is_null() && now["birth_date"] == was["birth_date"], "{}", was["name"]);
    }
}

/// A spreadsheet print of a carrier's export, as the agent prints it from Excel. Each row has ten cells. Edges come
/// from the widest text of each column, so nothing is cut off.
fn carrier_export(rows: &[[&str; 10]]) -> Vec<u8> {
    const HEADINGS: [&str; 10] = [
        "MbrLastName",
        "MbrFirstName",
        "Humana ID",
        "Mail ZipCd",
        "Mail Cnty",
        "Resident Address",
        "Resident Address 2",
        "Resident Address 3",
        "Resident City",
        "Resident State",
    ];
    let mut edges = vec![];
    let mut left = 60.0;
    for at in 0..10 {
        let widest =
            rows.iter().map(|r| r[at]).chain([HEADINGS[at]]).map(super::print::width).fold(0.0, f64::max);
        // Headings are bold, and wider than the estimate.
        let wide = 1.15 * widest + 80.0;
        edges.push((left, left + wide));
        left += wide;
    }
    assert!(left < 3200.0, "the export fits the page: {left}");
    let line = |cells: &[&str], y: f64, bold: bool| {
        let all: Vec<serde_json::Value> = cells
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.is_empty())
            .map(|(at, t)| {
                serde_json::json!({ "x": edges[at].0 + 5.0, "left": edges[at].0, "right": edges[at].1, "end": false,
                    "text": t, "gray": 0.08, "bold": bold })
            })
            .collect();
        serde_json::json!({ "y": y, "cells": all })
    };
    let mut drawn = vec![line(&HEADINGS, 130.0, true)];
    for (i, row) in rows.iter().enumerate() {
        drawn.push(line(row, 193.0 + 63.0 * i as f64, false));
    }
    let page = serde_json::json!({ "turn": 0.0, "top": 0.0, "bottom": 0.0, "scale": 1.0, "dx": 0.0, "dy": 0.0,
        "rows": drawn, "smudges": [], "edges": [] });
    super::vision::test::sheet(&serde_json::json!({ "size": super::print::SIZE, "pages": [page] }))
}

/// Owner decisions of the second round, on the sheet that motivated them: an Excel export with MbrLastName,
/// MbrFirstName, Humana ID, Mail ZipCd, Mail Cnty and the resident address in five columns. Customers in Nura have
/// no ZIPs. Some have a member ID and some a street. Every person and ID is invented, and the IDs start with X.
#[test]
fn a_carrier_export_fills_zips_and_counties_by_member_id_and_street() {
    let bench = Bench::new();
    let ruth = bench.customer(row! { "name" => "Ruth Alvarez", "member_id" => "XH10000001" });
    let harold = bench.customer(row! { "name" => "Harold Finch", "address" => "9 Oak Ave" });
    let joan = bench.customer(row! { "name" => "Joan Park", "member_id" => "XH10000004" });
    // Her namesake, who must never get Joan's values.
    let other_joan = bench.customer(row! { "name" => "Joan Park", "phone" => "555-555-0120" });
    let flora = bench.customer(row! { "name" => "Flora Moss", "member_id" => "XH10000003" });
    let edward = bench.customer(row! { "name" => "Edward Vale" });
    let nina = bench.customer(row! { "name" => "Nina Cole", "member_id" => "XH10000006" });
    let ivy = bench.customer(row! { "name" => "Ivy Chen", "address" => "2 Fir Way" });
    let before: Vec<Row> = bench.customers();
    assert!(before.iter().all(|p| p["zip"].is_null()));

    let print = carrier_export(&[
        ["ALVAREZ", "RUTH", "XH10000001", "45040", "Warren", "12 Elm St", "", "", "Mason", "OH"],
        ["FINCH", "HAROLD", "XH10000002", "45044", "Butler", "9 Oak Ave", "", "", "Hamilton", "OH"],
        ["PARK", "JOAN", "XH10000004", "45036", "Warren", "77 Birch Rd", "", "", "Lebanon", "OH"],
        ["MOSS", "FLORA", "XH10000003", "45040", "", "4 Pine Ct", "Apt 2", "", "Mason", "OH"],
        ["VALE", "EDWARD", "XH10000005", "45040", "Warren", "3 Pine Ct", "", "", "Mason", "OH"],
        ["TRAN", "GUS", "XH10000007", "45040", "Warren", "5 Ash Ln", "", "", "Mason", "OH"],
        ["COLE", "NINA", "XH10000099", "45040", "Warren", "6 Ash Ln", "", "", "Mason", "OH"],
        ["CHEN", "IVY", "", "45040", "Warren", "2 Fir Way", "Unit 5", "", "Mason", "OH"],
        ["MOSS", "FLORA", "XH10000003", "45040", "Warren", "4 Pine Ct", "Apt 2", "", "Mason", "OH"],
    ]);
    bench.fill(&[print]);
    let group = bench.db(|db| records::groups(db)).unwrap().remove(0);
    assert_eq!(
        group.mapping.iter().map(|m| m.as_deref()).collect::<Vec<_>>(),
        [
            Some("last_name"),
            Some("first_name"),
            Some("member_id"),
            Some("zip"),
            Some("county"),
            Some("address"),
            Some("address2"),
            Some("address3"),
            Some("city"),
            Some("state"),
        ],
        "{:?}",
        group.headings
    );
    bench.confirm();
    settle_fill(&bench);

    let plan = bench.review();
    let kind = |paper: &str| entry(&plan, paper).kind;
    for (paper, want) in [
        ("RUTH ALVAREZ", Kind::Ready),
        ("HAROLD FINCH", Kind::Ready),
        ("JOAN PARK", Kind::Ready),
        ("FLORA MOSS", Kind::Ready),
        ("EDWARD VALE", Kind::Question),
        ("GUS TRAN", Kind::NotInNura),
        ("NINA COLE", Kind::Question),
        ("IVY CHEN", Kind::Ready),
    ] {
        assert_eq!(kind(paper), want, "{paper}: {plan:#?}");
    }
    // Flora is printed twice and is one customer.
    assert_eq!(plan.entries.iter().filter(|e| e.paper_name == "FLORA MOSS").count(), 1, "{plan:#?}");
    assert_eq!(entry(&plan, "JOAN PARK").customer.as_ref().unwrap().id, joan);
    assert_eq!(entry(&plan, "NINA COLE").candidates[0].differ, [fill::Detail::MemberId]);
    assert_eq!((plan.summary.customers, plan.summary.questions, plan.summary.skipped.not_in_nura), (5, 2, 1));
    assert!(differ(entry(&plan, "IVY CHEN")).is_empty(), "a unit and the town only add to her street");
    let harold_county = entry(&plan, "HAROLD FINCH").fills.iter().find(|f| f.field == "county_fips").cloned();
    assert_eq!(
        harold_county.map(|f| (f.value, f.from)),
        Some((Some("39017".into()), fill::From::Paper)),
        "45044 crosses a county line, and the County column names Butler"
    );

    // Reading can spell one of Flora's two rows a little differently. A Cyrillic H read in OH becomes the Latin one
    // with a mark, but another misread letter can stay. Then her rows disagree on the address, and the user picks
    // the one that reads right.
    let want_address = "4 Pine Ct, Apt 2, Mason, OH";
    if let Some(c) = entry(&plan, "FLORA MOSS").conflicts.iter().find(|c| c.field == "address") {
        let (row, _) = c.values.iter().find(|(_, v)| v == want_address).expect("one row reads right");
        bench.fill_decide(row, Some(&flora), "approved", &["address"]).unwrap();
    }
    assert_eq!(bench.review().summary.customers, 5);
    let done = bench.apply(5).unwrap();
    assert!(done.receipt.is_some());
    // Flora's second row was part of her entry, so it isn't left over as changed.
    let after = bench.review();
    assert_eq!((after.summary.changed, after.summary.questions), (0, 2), "{after:#?}");
    let got = |id: &str, field: &str| bench.row(id)[field].as_str().map(str::to_owned);
    for (id, zip, county) in [
        (&ruth, "45040", "39165"),
        (&harold, "45044", "39017"),
        (&joan, "45036", "39165"),
        (&flora, "45040", "39165"),
        (&ivy, "45040", "39165"),
    ] {
        assert_eq!((got(id, "zip").as_deref(), got(id, "county_fips").as_deref()), (Some(zip), Some(county)));
    }
    assert_eq!(got(&flora, "address").as_deref(), Some(want_address));
    assert_eq!(got(&ruth, "address").as_deref(), Some("12 Elm St, Mason, OH"));
    assert_eq!(got(&harold, "member_id").as_deref(), Some("XH10000002"));
    assert_eq!(got(&ivy, "address").as_deref(), Some("2 Fir Way"), "a value in Nura never changes");
    // Nobody else changed.
    for id in [&other_joan, &edward, &nina] {
        let was = before.iter().find(|r| r["id"] == id.as_str()).unwrap();
        assert_eq!(&bench.row(id)["version"], &was["version"], "{}", was["name"]);
    }
}

/// Verification: a "Humana ID" column where some rows print a Medicare ID. Such a value is never kept as a member
/// ID or as text anywhere, and it still finds its person by the match tag. Every person and ID is invented.
#[test]
fn a_medicare_id_in_a_carrier_id_column_is_never_kept() {
    let bench = Bench::new();
    let sealer = bench.shared.vault().sealer().unwrap();
    let nina = bench.customer(row! { "name" => "Nina Cole" });
    let omar = bench.customer(row! { "name" => "Omar Diaz" });
    let ruth = bench.customer(row! { "name" => "Ruth Alvarez", "member_id" => "XH10000001" });
    let gus = bench.customer(row! { "name" => "Gus Tran", "member_id" => "XH10000007" });
    let ivy = bench.customer(row! { "name" => "Ivy Chen", "member_id" => "XH10000008" });
    bench
        .db(|db| protected::save(db, &sealer, &nina, protected::Field::MedicareId, Some("1EG4-TE5-MK73")))
        .unwrap();
    let print = carrier_export(&[
        ["ALVAREZ", "RUTH", "XH10000001", "45040", "Warren", "12 Elm St", "", "", "Mason", "OH"],
        ["COLE", "NINA", "1EG4-TE5-MK73", "45040", "Warren", "6 Ash Ln", "", "", "Mason", "OH"],
        ["DIAZ", "OMAR", "2EG4TE5MK73", "45040", "Warren", "7 Ash Ln", "", "", "Mason", "OH"],
        ["TRAN", "GUS", "XH10000007", "45040", "Warren", "5 Ash Ln", "", "", "Mason", "OH"],
        ["CHEN", "IVY", "XH10000008", "45040", "Warren", "2 Fir Way", "", "", "Mason", "OH"],
    ]);
    bench.fill(&[print]);
    bench.confirm();
    settle_fill(&bench);
    let plan = bench.review();
    let found = entry(&plan, "NINA COLE");
    assert_eq!(
        (found.kind, found.customer.as_ref().map(|c| c.id.as_str())),
        (Kind::Ready, Some(nina.as_str()))
    );
    assert!(found.fills.iter().all(|f| f.field != "member_id"), "{found:#?}");
    assert_eq!(
        entry(&plan, "OMAR DIAZ").kind,
        Kind::Question,
        "only the name, and a Medicare ID Nura doesn't have"
    );
    let shown = serde_json::to_string(&plan).unwrap().to_uppercase();
    for id in ["1EG4TE5MK73", "2EG4TE5MK73"] {
        let runs: Vec<String> = (0..=id.len() - 4).map(|i| id[i..i + 4].to_owned()).collect();
        let stored: Vec<String> = bench.db(|db| {
            rows(
                db,
                "SELECT coalesce(words, '[]') AS kept FROM scan_page UNION ALL SELECT cells FROM scan_record",
                [],
            )
            .unwrap()
            .iter()
            .flat_map(|r| texts(&serde_json::from_str(r["kept"].as_str().unwrap()).unwrap()))
            .collect()
        });
        let plain: Vec<String> = stored.iter().map(|t| t.replace(['-', ' '], "").to_uppercase()).collect();
        assert!(plain.iter().all(|t| runs.iter().all(|r| !t.contains(r.as_str()))), "{stored:?}");
        assert!(!shown.replace('-', "").contains(id));
    }
    bench.fill_decide(&entry(&plan, "OMAR DIAZ").id, Some(&omar), "approved", &[]).unwrap();
    let ready = bench.review().summary.customers;
    bench.apply(ready).unwrap();
    for id in [&nina, &omar] {
        let row = bench.row(id);
        assert!(row["member_id"].is_null(), "{row:?}");
        assert_eq!(row["zip"], "45040");
    }
    for (id, member) in [(&ruth, "XH10000001"), (&gus, "XH10000007"), (&ivy, "XH10000008")] {
        assert_eq!(bench.row(id)["member_id"], member);
    }
}

/// A fill scan of a printed list whose words are given, without Vision, for tests outside this module. Each
/// row is a name, a birth date, a phone and an address. Returns the plan after the review.
pub fn fill_typed(db: &mut Connection, people: &[[&str; 4]]) -> Plan {
    start(db, true, Mode::Fill).unwrap();
    let head: &[(f64, &str)] = &[(0.04, "Name"), (0.26, "DOB"), (0.38, "Phone"), (0.55, "Address")];
    let mut lines: Vec<(f64, Vec<(f64, &str)>)> = vec![(0.10, head.to_vec())];
    for (i, person) in people.iter().enumerate() {
        let at = [0.04, 0.26, 0.38, 0.55];
        lines.push((0.14 + 0.04 * i as f64, at.into_iter().zip(person.iter().copied()).collect()));
    }
    let rows: Vec<(f64, &[(f64, &str)])> = lines.iter().map(|(y, l)| (*y, &l[..])).collect();
    let words = layout::tests::page("p", &rows).words;
    db.execute(
        "INSERT INTO scan_page (id, scan_id, position, name, source_hash, file, wrapped, size, state, words)
         SELECT 'p', id, 1, 'p', 'p', 'p', x'', 0, 'read', ?1 FROM scan",
        [json(&words).unwrap()],
    )
    .unwrap();
    records::rebuild(db).unwrap();
    for group in records::groups(db).unwrap() {
        records::matched(db, &group.signature, &group.mapping, None).unwrap();
    }
    fill::refresh(db).unwrap();
    fill::plan(db).unwrap()
}

/// Applies the fill that `fill_typed` planned.
pub fn fill_typed_apply(db: &mut Connection, expected: usize) -> Outcome {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::vault::store::Store::new(dir.path(), crate::vault::crypto::Key::random());
    let choice = Choice { status: "lead".into(), keep: false, finish: true };
    super::accept::fill(db, &store, &choice, &[], expected).unwrap()
}

#[test]
fn a_typed_list_fills_without_vision() {
    let mut db = crate::vault::db::memory();
    let ruth = customers::save(
        &mut db,
        None,
        row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12" },
        None,
        None,
    )
    .unwrap()
    .id
    .unwrap();
    let plan = fill_typed(
        &mut db,
        &[["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040"]],
    );
    assert_eq!(plan.summary.customers, 1, "{plan:#?}");
    fill_typed_apply(&mut db, 1);
    assert_eq!(live(&db, "customer", &ruth).unwrap()["zip"], "45040");
}

/// A customer printed twice who already has everything is one customer in the review, not two. Invented.
#[test]
fn a_customer_printed_twice_with_nothing_to_fill_counts_once() {
    let mut db = crate::vault::db::memory();
    let ruth = customers::save(
        &mut db,
        None,
        row! { "name" => "Ruth Alvarez", "birth_date" => "1958-04-12", "phone" => "555-555-0142",
        "address" => "12 Elm St, Mason OH 45040", "zip" => "45040" },
        None,
        None,
    )
    .unwrap()
    .id
    .unwrap();
    let row = ["ALVAREZ, RUTH", "04/12/1958", "(555) 555-0142", "12 Elm St, Mason OH 45040"];
    let plan = fill_typed(&mut db, &[row, row]);
    let nothing: Vec<&Entry> = plan.entries.iter().filter(|e| e.kind == Kind::Nothing).collect();
    assert_eq!((plan.summary.nothing, nothing.len()), (1, 1), "{plan:#?}");
    assert_eq!(
        (nothing[0].customer.as_ref().unwrap().id.as_str(), nothing[0].rows.len()),
        (ruth.as_str(), 1)
    );
}

#[path = "fill_data_review_tests.rs"]
mod fill_data_review;
