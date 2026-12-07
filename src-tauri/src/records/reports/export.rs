//! CSV files of lists, and the one way an unencrypted report reaches the disk.

#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::{
    collections::{HashMap, HashSet},
    ffi::CStr,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::atomic::Ordering,
};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    super::{
        consent::cell,
        counties, money,
        protected::{self, Field},
        rows, today,
    },
    pdf::dollars,
};
use crate::{
    app::{App, Shared, blocking, read},
    error::{AppError, Reason, Result, invalid},
    vault::{crypto::Key, crypto::random, seal::Sealer, store},
};

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum List {
    Customers,
    Policies,
    Plans,
    Activities,
    Tasks,
    Events,
    Documents,
}

/// How a stored value reads in the file.
#[derive(Clone, Copy)]
enum As {
    Text,
    Money,
    YesNo,
    /// "in_progress" becomes "In progress".
    Word,
    County,
    /// UTC seconds, as a local date and time.
    Instant,
    State,
    InForce,
    Residual,
    Commission,
}

type Column = (&'static str, &'static str, &'static str, As);

impl List {
    fn table(self) -> &'static str {
        match self {
            Self::Customers => "customer t",
            Self::Policies => "policy t JOIN customer c ON c.id = t.customer_id",
            Self::Plans => "plan t JOIN plan_type y ON y.id = t.plan_type_id",
            Self::Activities => {
                "activity t JOIN activity_type y ON y.id = t.type_id
                 LEFT JOIN customer c ON c.id = t.customer_id AND c.deleted_at IS NULL
                 LEFT JOIN event e ON e.id = t.event_id AND e.deleted_at IS NULL"
            }
            Self::Tasks => {
                "task t LEFT JOIN customer c ON c.id = t.customer_id AND c.deleted_at IS NULL
                 LEFT JOIN event e ON e.id = t.event_id AND e.deleted_at IS NULL"
            }
            Self::Events => "event t",
            Self::Documents => {
                "document t LEFT JOIN document_version v ON v.id = t.current_version_id
                 LEFT JOIN folder f ON f.id = t.folder_id AND f.deleted_at IS NULL"
            }
        }
    }

    /// Key, heading, SQL and how it reads.
    fn columns(self) -> &'static [Column] {
        match self {
            Self::Customers => &[
                ("name", "Name", "t.name", As::Text),
                ("first_name", "First name", "t.first_name", As::Text),
                ("last_name", "Last name", "t.last_name", As::Text),
                ("status", "Status", "t.status", As::Word),
                ("email", "Email", "t.email", As::Text),
                ("phone", "Phone", "t.phone", As::Text),
                ("address", "Address", "t.address", As::Text),
                ("zip", "ZIP", "t.zip", As::Text),
                ("county", "County", "t.county_fips", As::County),
                ("birth_date", "Birth date", "t.birth_date", As::Text),
                ("member_id", "Member ID", "t.member_id", As::Text),
                ("join_date", "Join date", "t.join_date", As::Text),
                ("current_coverage", "Current coverage", "t.current_coverage", As::Text),
                ("permission", "Permission to Contact (PTC)", "t.permission", As::Word),
                ("do_not_contact", "Do not contact", "t.do_not_contact", As::YesNo),
                ("notes", "Notes", "t.notes", As::Text),
            ],
            Self::Policies => &[
                ("customer", "Customer", "c.name", As::Text),
                ("plan", "Plan", "t.plan_name", As::Text),
                ("plan_type", "Plan type", "t.plan_type", As::Text),
                ("carrier", "Carrier", "t.carrier", As::Text),
                ("plan_year", "Plan year", "t.plan_year", As::Text),
                ("status", "Status", "t.id", As::State),
                ("in_force", "In force today", "t.id", As::InForce),
                ("sale_date", "Sale date", "t.sale_date", As::Text),
                ("effective_date", "Effective date", "t.effective_date", As::Text),
                ("end_date", "Last day", "t.end_date", As::Text),
                ("commission", "Expected commission", "t.id", As::Commission),
                ("residual", "Expected monthly residual", "t.id", As::Residual),
                ("policy_number", "Policy number", "t.policy_number", As::Text),
                ("notes", "Notes", "t.notes", As::Text),
                // Health information, so it is never chosen by itself.
                ("allowance", "Healthy Options Allowance, as printed", "t.allowance", As::Word),
                ("allowance_on", "Allowance scanned on", "t.allowance_on", As::Text),
            ],
            Self::Plans => &[
                ("name", "Name", "t.name", As::Text),
                ("type", "Type", "y.name", As::Text),
                ("carrier", "Carrier", "t.carrier", As::Text),
                ("plan_year", "Plan year", "t.plan_year", As::Text),
                (
                    "cms",
                    "CMS ID",
                    "nullif(concat_ws('-', t.cms_contract, t.cms_plan, t.cms_segment), '')",
                    As::Text,
                ),
                ("premium", "Monthly premium", "t.premium", As::Money),
                ("commission", "Usual commission", "t.default_commission", As::Money),
                ("residual", "Usual monthly residual", "t.default_residual", As::Money),
                ("retired_on", "Retired on", "t.retired_on", As::Text),
                ("coverage", "Coverage", "t.coverage", As::Text),
                ("description", "Description", "t.description", As::Text),
            ],
            Self::Activities => &[
                ("date", "Date", "t.date", As::Text),
                ("time", "Time", "t.time", As::Text),
                ("type", "Type", "y.name", As::Text),
                ("customer", "Customer", "c.name", As::Text),
                ("event", "Event", "e.name", As::Text),
                ("notes", "Notes", "t.notes", As::Text),
            ],
            Self::Tasks => &[
                ("title", "Title", "t.title", As::Text),
                ("due_date", "Due date", "t.due_date", As::Text),
                ("due_time", "Due time", "t.due_time", As::Text),
                ("state", "State", "t.state", As::Word),
                ("priority", "Priority", "t.priority", As::Word),
                ("purpose", "Purpose", "t.purpose", As::Word),
                ("customer", "Customer", "c.name", As::Text),
                ("event", "Event", "e.name", As::Text),
                ("notes", "Notes", "t.notes", As::Text),
            ],
            Self::Events => &[
                ("name", "Name", "t.name", As::Text),
                ("date", "Date", "t.date", As::Text),
                ("start_time", "Start", "t.start_time", As::Text),
                ("end_time", "End", "t.end_time", As::Text),
                ("status", "Status", "t.status", As::Word),
                ("kind", "Type", "t.kind", As::Word),
                ("location", "Location", "t.location", As::Text),
                ("capacity", "Capacity", "t.capacity", As::Text),
                (
                    "registered",
                    "Registered",
                    "(SELECT count(*) FROM event_attendee a WHERE a.event_id = t.id AND a.registered = 1 AND a.deleted_at IS NULL)",
                    As::Text,
                ),
                (
                    "attended",
                    "Came",
                    "(SELECT count(*) FROM event_attendee a WHERE a.event_id = t.id AND a.attended = 1 AND a.deleted_at IS NULL)",
                    As::Text,
                ),
                (
                    "cost",
                    "Cost",
                    "t.cost_marketing + t.cost_booth + t.cost_giveaway + t.cost_other",
                    As::Money,
                ),
                ("notes", "Notes", "t.notes", As::Text),
            ],
            Self::Documents => &[
                ("name", "Name", "t.name", As::Text),
                ("category", "Category", "t.category", As::Word),
                ("folder", "Folder", "f.name", As::Text),
                ("type", "File type", "v.mime", As::Text),
                ("size", "Bytes", "v.size", As::Text),
                ("added", "Added", "v.added_at", As::Instant),
                ("description", "Description", "t.description", As::Text),
            ],
        }
    }

    fn file(self) -> &'static CStr {
        match self {
            Self::Customers => c"customers.csv",
            Self::Policies => c"policies.csv",
            Self::Plans => c"plans.csv",
            Self::Activities => c"activities.csv",
            Self::Tasks => c"tasks.csv",
            Self::Events => c"events.csv",
            Self::Documents => c"documents.csv",
        }
    }
}

/// The keys of a list's columns, in order. The assistant's `export_list` offers the same, and its test
/// checks them against these.
#[cfg(test)]
pub fn column_keys(list: List) -> Vec<&'static str> {
    list.columns().iter().map(|(key, ..)| *key).collect()
}

/// Exactly the chosen records, in the given order, with only the chosen columns.
#[derive(Deserialize, Clone, Debug)]
pub struct Wanted {
    list: List,
    ids: Vec<String>,
    columns: Vec<String>,
    #[serde(default)]
    protected: Vec<Field>,
}

impl Wanted {
    fn chosen(&self) -> Result<Vec<&'static Column>> {
        let all = self.list.columns();
        if self.columns.iter().any(|c| !all.iter().any(|(key, ..)| key == c)) {
            return invalid("columns", Reason::NotAllowed);
        }
        if !self.protected.is_empty() && self.list != List::Customers {
            return invalid("columns", Reason::NotAllowed);
        }
        let chosen: Vec<_> = all.iter().filter(|(key, ..)| self.columns.iter().any(|c| c == key)).collect();
        if chosen.is_empty() && self.protected.is_empty() {
            return invalid("columns", Reason::Required);
        }
        Ok(chosen)
    }
}

fn word(text: &str) -> String {
    let mut out = text.replace('_', " ");
    if let Some(first) = out.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    out
}

/// Dashes keep a spreadsheet from reading it as a number and dropping a leading zero.
fn grouped(field: Field, v: &str) -> Zeroizing<String> {
    Zeroizing::new(match field {
        Field::Ssn if v.len() == 9 && v.is_ascii() => format!("{}-{}-{}", &v[..3], &v[3..5], &v[5..]),
        Field::MedicareId if v.len() == 11 && v.is_ascii() => {
            format!("{}-{}-{}", &v[..4], &v[4..7], &v[7..])
        }
        _ => v.to_owned(),
    })
}

fn csv(db: &Connection, wanted: &Wanted, release: Option<(&Sealer, &Key)>) -> Result<Zeroizing<Vec<u8>>> {
    let columns = wanted.chosen()?;
    if wanted.ids.is_empty() {
        return invalid("ids", Reason::Required);
    }
    if !wanted.protected.is_empty() && release.is_none() {
        return Err(AppError::TouchUnavailable);
    }
    let fields: Vec<String> = columns.iter().map(|(key, _, sql, _)| format!("{sql} AS {key}")).collect();
    let fields = if fields.is_empty() { String::new() } else { format!(", {}", fields.join(", ")) };
    let found: HashMap<String, super::super::Row> = rows(
        db,
        &format!("SELECT t.id AS row_id{fields} FROM {} WHERE t.deleted_at IS NULL", wanted.list.table()),
        [],
    )?
    .into_iter()
    .map(|r| (r["row_id"].as_str().unwrap_or_default().to_owned(), r))
    .collect();
    let policies: HashMap<String, money::Policy> = if wanted.list == List::Policies {
        money::load(db)?.into_iter().map(|p| (p.id.clone(), p)).collect()
    } else {
        HashMap::new()
    };
    let day = today();
    let mut heads: Vec<String> = columns.iter().map(|(_, label, ..)| cell(label)).collect();
    for field in &wanted.protected {
        heads.push(cell(match field {
            Field::Ssn => "Social Security number",
            Field::MedicareId => "Medicare ID",
        }));
    }
    // The mark tells spreadsheets that the text is UTF-8.
    let mut out = Zeroizing::new(Vec::with_capacity(256 * (wanted.ids.len() + 1)));
    out.extend_from_slice(format!("\u{feff}{}\r\n", heads.join(",")).as_bytes());
    let mut seen = HashSet::new();
    for id in &wanted.ids {
        if !seen.insert(id) {
            continue;
        }
        let row = found.get(id).ok_or(AppError::NotFound)?;
        let policy = policies.get(id);
        let mut first = true;
        let mut push = |text: &str| {
            if !std::mem::take(&mut first) {
                out.push(b',');
            }
            out.extend_from_slice(Zeroizing::new(cell(text)).as_bytes());
        };
        for (key, _, _, how) in &columns {
            let value = &row[*key];
            let plain = || match value {
                serde_json::Value::Null => String::new(),
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let cents = |amount: Option<i64>| amount.map(dollars).unwrap_or_default();
            push(&match how {
                As::Text => plain(),
                As::Money => cents(value.as_i64()),
                As::YesNo => (if value == 1 { "Yes" } else { "No" }).to_owned(),
                As::Word => word(&plain()),
                As::County => match value.as_str().and_then(counties::find) {
                    Some((county, state)) => format!("{county}, {state}"),
                    None => String::new(),
                },
                As::Instant => value
                    .as_i64()
                    .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
                    .map(|at| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default(),
                As::State => policy.map(|p| word(p.state(day))).unwrap_or_default(),
                As::InForce => match policy.and_then(|p| p.in_force(day)) {
                    Some(true) => "Yes".into(),
                    Some(false) => "No".into(),
                    None => "Unknown".into(),
                },
                As::Residual => cents(policy.and_then(|p| p.residual_in(day))),
                As::Commission => cents(policy.and_then(|p| p.commission)),
            });
        }
        if let Some((sealer, key)) = release {
            for field in &wanted.protected {
                match protected::open(db, sealer, key, id, *field) {
                    Ok(value) => push(&grouped(*field, &value)),
                    Err(AppError::NotFound) => push(""),
                    Err(error) => return Err(error),
                }
            }
        }
        out.extend_from_slice(b"\r\n");
    }
    Ok(out)
}

/// Asks where to save. None when the user cancels.
#[cfg(target_os = "macos")]
fn choose(name: &CStr) -> Result<Option<PathBuf>> {
    let mut path = vec![0u8; 4096];
    let len = unsafe {
        super::super::consent::ns_choose_save(name.as_ptr(), path.as_mut_ptr(), path.len() as isize)
    };
    if len <= 0 {
        return Ok(None);
    }
    path.truncate(len as usize);
    String::from_utf8(path).map(|p| Some(p.into())).map_err(|_| AppError::Storage)
}

/// Writes one whole file or nothing. `begin` and `end` record the temporary path, so a crash is
/// cleaned up at the next unlock.
fn write_copy(
    target: &Path,
    bytes: &[u8],
    alive: &dyn Fn() -> bool,
    begin: impl FnOnce(&Path) -> Result<()>,
    end: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let folder = target.parent().ok_or(AppError::Storage)?;
    let partial = folder.join(format!(".nura-{}.partial", hex::encode(random::<16>())));
    begin(&partial)?;
    let written = (|| {
        let mut out = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&partial)?;
        out.write_all(bytes)?;
        out.sync_all()?;
        drop(out);
        if !alive() {
            return Err(AppError::Locked);
        }
        // Replacing a folder or following a link is never what the user meant.
        if fs::symlink_metadata(target).is_ok_and(|m| !m.is_file()) {
            return Err(AppError::Conflict);
        }
        fs::rename(&partial, target)?;
        Ok(())
    })();
    if written.is_err() {
        match fs::remove_file(&partial) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            // The recorded path lets the next unlock try again.
            Err(_) => return Err(AppError::PartialLeft),
        }
    }
    let _ = end(&partial);
    written
}

/// Asks where to save, then makes the content and writes it. Returns false when the user cancels.
#[cfg(target_os = "macos")]
pub fn save_as(
    shared: &Shared,
    epoch: u64,
    name: &CStr,
    make: impl FnOnce() -> Result<Zeroizing<Vec<u8>>>,
) -> Result<bool> {
    shared.vault().require_open()?;
    let Some(path) = choose(name)? else { return Ok(false) };
    write_if_open(shared, epoch, &path, make)?;
    Ok(true)
}

/// iOS has no save panel. Makes the content in a private temporary folder, offers it in the share
/// sheet (which has Save to Files), then removes it. Returns false when the user cancels.
#[cfg(target_os = "ios")]
pub fn save_as(
    shared: &Shared,
    epoch: u64,
    name: &CStr,
    make: impl FnOnce() -> Result<Zeroizing<Vec<u8>>>,
) -> Result<bool> {
    use super::super::handoff;
    shared.vault().require_open()?;
    let name = name.to_str().map_err(|_| AppError::Storage)?;
    let folder = handoff::share_folder()?;
    let path = folder.join(name);
    // The vault is not held while the sheet is open, so a lock can close it.
    let shared_it = write_if_open(shared, epoch, &path, make).and_then(|()| handoff::share(&[path]));
    let _ = fs::remove_dir_all(&folder);
    shared_it
}

fn write_if_open(
    shared: &Shared,
    epoch: u64,
    path: &Path,
    make: impl FnOnce() -> Result<Zeroizing<Vec<u8>>>,
) -> Result<()> {
    // A lock while the panel was open ends this export, even if the vault is open again.
    let alive = || shared.epoch.load(Ordering::SeqCst) == epoch;
    if !alive() {
        return Err(AppError::Locked);
    }
    let bytes = make()?;
    write_copy(
        path,
        &bytes,
        &alive,
        |partial| store::note_export(shared.vault().require_open()?, partial),
        |partial| store::forget_export(shared.vault().require_open()?, partial),
    )
}

fn content(
    shared: &Shared,
    epoch: u64,
    wanted: &Wanted,
    passphrase: Option<&str>,
) -> Result<Zeroizing<Vec<u8>>> {
    if wanted.protected.is_empty() {
        return csv(shared.vault().require_open()?, wanted, None);
    }
    let key = protected::release(shared, epoch, passphrase, "export protected details")?;
    let vault = shared.vault();
    let sealer = vault.sealer()?;
    csv(vault.require_open()?, wanted, Some((&sealer, &key)))
}

#[derive(Serialize)]
pub struct Choice {
    key: &'static str,
    label: &'static str,
}

#[tauri::command]
pub async fn export_columns(shared: App<'_>, list: List) -> Result<Vec<Choice>> {
    read(&shared, move |_| Ok(list.columns().iter().map(|(key, label, ..)| Choice { key, label }).collect()))
        .await
}

/// Returns false when the user cancels the save panel. Protected fields need a fresh check every time.
#[tauri::command]
pub async fn export_list(shared: App<'_>, wanted: Wanted, passphrase: Option<String>) -> Result<bool> {
    let passphrase = passphrase.map(Zeroizing::new);
    blocking(&shared, move |s, epoch| {
        // Say what is wrong before asking for a place.
        wanted.chosen()?;
        save_as(s, epoch, wanted.list.file(), || {
            content(s, epoch, &wanted, passphrase.as_ref().map(|p| p.as_str()))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Mutex, atomic::AtomicU64},
        time::Instant,
    };

    use super::{
        super::tests::{customer, policy, put},
        *,
    };
    use crate::{
        records::customers,
        row,
        vault::{Vault, db::memory, seal::test_sealer},
    };

    fn wanted(list: List, ids: &[&String], columns: &[&str]) -> Wanted {
        Wanted {
            list,
            ids: ids.iter().map(|s| s.to_string()).collect(),
            columns: columns.iter().map(|s| s.to_string()).collect(),
            protected: vec![],
        }
    }

    fn text(db: &Connection, wanted: &Wanted) -> String {
        String::from_utf8(csv(db, wanted, None).unwrap().to_vec()).unwrap()
    }

    #[test]
    fn exactly_the_chosen_records_and_columns_in_order() {
        let mut db = memory();
        let (ann, bea, _cy) = (customer(&mut db, "Ann"), customer(&mut db, "Bea"), customer(&mut db, "Cy"));
        let file = text(&db, &wanted(List::Customers, &[&bea, &ann, &bea], &["status", "name"]));
        assert_eq!(file, "\u{feff}\"Name\",\"Status\"\r\n\"Bea\",\"Lead\"\r\n\"Ann\",\"Lead\"\r\n");
        let missing = "gone".to_owned();
        assert_eq!(
            csv(&db, &wanted(List::Customers, &[&ann, &missing], &["name"]), None).err(),
            Some(AppError::NotFound)
        );
        for (columns, reason) in [(vec!["ssn"], Reason::NotAllowed), (vec![], Reason::Required)] {
            assert_eq!(
                csv(&db, &wanted(List::Customers, &[&ann], &columns), None).err(),
                Some(AppError::Invalid { field: "columns", reason })
            );
        }
        assert!(csv(&db, &wanted(List::Customers, &[], &["name"]), None).is_err());
    }

    #[test]
    fn formulas_are_stored_as_text() {
        let mut db = memory();
        for start in ["=", "+", "-", "@", "\t", "\r"] {
            let id = put(&mut db, "customer", row! { "first_name" => format!("{start}1\"2,3\nx") });
            let file = text(&db, &wanted(List::Customers, &[&id], &["name"]));
            assert_eq!(file, format!("\u{feff}\"Name\"\r\n\"'{start}1\"\"2,3\nx\"\r\n"));
        }
    }

    #[test]
    fn every_list_and_column_can_be_exported() {
        let mut db = memory();
        let ann = customer(&mut db, "Ann");
        let sold = policy(&mut db, &ann, "active", "2020-01-01", "");
        let plan = put(
            &mut db,
            "plan",
            row! { "name" => "P", "plan_type_id" => "pt-drug", "carrier" => "C", "cms_contract" => "H1234", "cms_plan" => "001", "premium" => 0 },
        );
        let activity = put(
            &mut db,
            "activity",
            row! { "type_id" => "at-call", "date" => "2026-01-01", "customer_id" => ann },
        );
        let task = put(&mut db, "task", row! { "title" => "T", "due_date" => "2026-01-01" });
        let event = put(
            &mut db,
            "event",
            row! { "name" => "E", "kind" => "seminar", "date" => "2026-01-01", "cost_booth" => 123_456 },
        );
        let document = put(&mut db, "document", row! { "name" => "D" });
        for (list, id, expected) in [
            (List::Customers, &ann, "\"Ann\",\"Ann\",\"\",\"Lead\""),
            (List::Policies, &sold, "\"Active\",\"Yes\",\"\",\"2020-01-01\",\"\",\"$10.00\",\"$1.00\""),
            (List::Plans, &plan, "\"H1234-001\",\"$0.00\",\"\""),
            (List::Activities, &activity, "\"2026-01-01\",\"\",\"Call\",\"Ann\""),
            (List::Tasks, &task, "\"T\",\"2026-01-01\",\"\",\"Open\",\"Medium\""),
            (List::Events, &event, "\"$1,234.56\""),
            (List::Documents, &document, "\"D\",\"General\""),
        ] {
            let columns: Vec<&str> = list.columns().iter().map(|(key, ..)| *key).collect();
            let file = text(&db, &wanted(list, &[id], &columns));
            assert!(file.contains(expected), "{list:?} {file}");
        }
    }

    #[test]
    fn protected_fields_need_the_released_key_and_the_customer_list() {
        let mut db = memory();
        let (sealer, key) = test_sealer();
        let ann = customers::save(&mut db, None, row! { "name" => "Ann" }, None, None).unwrap().id.unwrap();
        let bea = customer(&mut db, "Bea");
        protected::save(&mut db, &sealer, &ann, Field::Ssn, Some("012-34-5678")).unwrap();
        let mut ask = wanted(List::Customers, &[&ann, &bea], &["name"]);
        assert!(!text(&db, &ask).contains("5678"));
        ask.protected = vec![Field::Ssn];
        assert_eq!(csv(&db, &ask, None).err(), Some(AppError::TouchUnavailable));
        let wrong = Key::random();
        assert_eq!(csv(&db, &ask, Some((&sealer, &wrong))).err(), Some(AppError::Damaged));
        let file = csv(&db, &ask, Some((&sealer, &key))).unwrap();
        let file = String::from_utf8(file.to_vec()).unwrap();
        assert!(file.ends_with("\"Ann\",\"012-34-5678\"\r\n\"Bea\",\"\"\r\n"));
        let mut other = wanted(List::Tasks, &[&ann], &["title"]);
        other.protected = vec![Field::Ssn];
        assert!(other.chosen().is_err());
    }

    #[test]
    fn a_fresh_check_is_required_every_time() {
        const PASS: &str = "orchard teacup sunday";
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create(PASS).unwrap();
        let sealer = vault.sealer().unwrap();
        let ann = customer(vault.require_open_mut().unwrap(), "Ann");
        protected::save(vault.require_open_mut().unwrap(), &sealer, &ann, Field::Ssn, Some("123-45-6789"))
            .unwrap();
        let shared = Shared {
            vault: Mutex::new(vault),
            activity: Mutex::new(Instant::now()),
            epoch: AtomicU64::new(0),
            window: AtomicU64::new(0),
        };
        let mut ask = wanted(List::Customers, &[&ann], &["name"]);
        ask.protected = vec![Field::Ssn];
        assert!(content(&shared, 0, &ask, Some(PASS)).is_ok());
        assert!(matches!(
            content(&shared, 0, &ask, Some("marble lantern friday")),
            Err(AppError::WrongPassphrase { .. })
        ));
        // The mailing list goes the same way, so it is private and replaces a file only when it is whole.
        {
            use std::os::unix::fs::PermissionsExt;
            let out = tempfile::tempdir().unwrap();
            let target = out.path().join("mailing.csv");
            let mut review = None;
            write_if_open(&shared, 0, &target, || {
                super::super::super::consent::mailing_bytes(
                    shared.vault().require_open()?,
                    std::slice::from_ref(&ann),
                    &mut review,
                )
            })
            .unwrap();
            assert!(review.is_some());
            assert!(fs::read(&target).unwrap().starts_with(b"Name,Address"));
            assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // A lock request during the check, or while the panel was open, ends it.
        shared.epoch.store(1, Ordering::SeqCst);
        let out = tempfile::tempdir().unwrap();
        let target = out.path().join("a.csv");
        ask.protected.clear();
        assert_eq!(
            write_if_open(&shared, 0, &target, || content(&shared, 0, &ask, None)),
            Err(AppError::Locked)
        );
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0);
        write_if_open(&shared, 1, &target, || content(&shared, 1, &ask, None)).unwrap();
        let notes: i64 = shared
            .vault()
            .require_open()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM setting WHERE value LIKE '%partial%' OR name LIKE '%partial%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!((fs::read_dir(out.path()).unwrap().count(), notes), (1, 0));
    }

    #[test]
    fn a_failed_write_leaves_nothing_and_keeps_the_old_file() {
        let out = tempfile::tempdir().unwrap();
        let target = out.path().join("list.csv");
        fs::write(&target, "old").unwrap();
        let names = || {
            let mut all: Vec<String> = fs::read_dir(out.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            all.sort();
            all
        };
        let ok = |_: &Path| Ok(());
        assert_eq!(write_copy(&target, b"new", &|| false, ok, ok), Err(AppError::Locked));
        assert_eq!(
            write_copy(&target, b"new", &|| true, |_| Err(AppError::Locked), ok),
            Err(AppError::Locked)
        );
        assert_eq!((fs::read(&target).unwrap(), names()), (b"old".to_vec(), vec!["list.csv".to_owned()]));
        // The folder becomes read-only, so the partial file can't be removed.
        use std::os::unix::fs::PermissionsExt;
        let allow = |mode| fs::set_permissions(out.path(), fs::Permissions::from_mode(mode)).unwrap();
        let stuck = || {
            allow(0o555);
            false
        };
        assert_eq!(write_copy(&target, b"new", &stuck, ok, ok), Err(AppError::PartialLeft));
        allow(0o755);
        fs::remove_file(out.path().join(names().iter().find(|n| n.ends_with(".partial")).unwrap())).unwrap();
        write_copy(&target, b"new", &|| true, ok, ok).unwrap();
        assert_eq!((fs::read(&target).unwrap(), names()), (b"new".to_vec(), vec!["list.csv".to_owned()]));
        // When the partial file can't be removed, the error says so.
        let stuck = |partial: &Path| {
            fs::create_dir(partial).unwrap();
            fs::write(partial.join("x"), "").unwrap();
            Ok(())
        };
        assert_eq!(write_copy(&target, b"newer", &|| true, stuck, ok), Err(AppError::PartialLeft));
        assert_eq!(fs::read(&target).unwrap(), b"new");
        let partial = names().into_iter().find(|n| n.ends_with(".partial")).unwrap();
        fs::remove_dir_all(out.path().join(partial)).unwrap();
        let folder = out.path().join("folder");
        fs::create_dir(&folder).unwrap();
        assert_eq!(write_copy(&folder, b"new", &|| true, ok, ok), Err(AppError::Conflict));
        assert_eq!(names(), ["folder", "list.csv"]);
    }
}
