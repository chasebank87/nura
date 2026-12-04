//! Importing customers from a CSV file. Nothing is written before the user sees the preview.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use rusqlite::Connection;
use serde::Serialize;

use super::{
    Batch, Receipt, Row, customers,
    merge::{Index, Likely},
};
use crate::{
    app::{App, read, write},
    error::{AppError, Reason, Result, invalid},
};

const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_ROWS: usize = 20_000;
/// SSN, Medicare ID and permission are left out on purpose.
pub const FIELDS: &[&str] = &[
    "name",
    "email",
    "phone",
    "address",
    "zip",
    "birth_date",
    "member_id",
    "join_date",
    "status",
    "current_coverage",
    "notes",
];

/// Columns that hold part of the name, in place of a whole name.
const NAME_PARTS: [&str; 2] = ["first_name", "last_name"];

/// Reads quoted cells, doubled quotes and line breaks inside quotes. Returns each record with its row number.
fn parse(text: &str) -> Result<Vec<(usize, Vec<String>)>> {
    if text.len() > MAX_BYTES {
        return invalid("file", Reason::TooLong);
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let head = text.lines().next().unwrap_or_default();
    let mark =
        [',', ';', '\t'].into_iter().max_by_key(|c| (head.matches(*c).count(), *c == ',')).unwrap_or(',');
    let mut out = vec![];
    let (mut record, mut cell, mut quoted, mut was_quoted) = (vec![], String::new(), false, false);
    let mut number = 1;
    let mut chars = text.chars().peekable();
    loop {
        let c = chars.next();
        match c {
            Some('"') if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            Some('"') if quoted => quoted = false,
            Some(c) if quoted => cell.push(c),
            Some('"') if cell.trim().is_empty() && !was_quoted => {
                cell.clear();
                (quoted, was_quoted) = (true, true);
            }
            Some(c) if c == mark => {
                record.push(std::mem::take(&mut cell).trim().to_owned());
                was_quoted = false;
            }
            Some('\r' | '\n') | None => {
                if quoted {
                    // The file ends inside a quoted cell, so the rest can't be trusted.
                    return invalid("file", Reason::Format);
                }
                if c == Some('\r') && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                record.push(std::mem::take(&mut cell).trim().to_owned());
                was_quoted = false;
                let record = std::mem::take(&mut record);
                if record.iter().any(|c| !c.is_empty()) {
                    out.push((number, record));
                }
                number += 1;
                if out.len() > MAX_ROWS + 1 {
                    return invalid("file", Reason::TooLong);
                }
                if c.is_none() {
                    break;
                }
            }
            Some(c) => cell.push(c),
        }
    }
    if out.len() < 2 { invalid("file", Reason::Required) } else { Ok(out) }
}

/// Matches common column names. The user can change any of them.
pub fn guess(headers: &[String]) -> HashMap<String, usize> {
    let names: &[(&str, &[&str])] = &[
        ("name", &["name", "fullname", "customer", "customername", "client", "clientname"]),
        ("email", &["email", "emailaddress", "mail"]),
        ("phone", &["phone", "phonenumber", "mobile", "cell", "telephone"]),
        ("address", &["address", "streetaddress", "street", "mailingaddress"]),
        ("zip", &["zip", "zipcode", "postalcode", "postcode"]),
        ("birth_date", &["birthdate", "dateofbirth", "dob", "birthday", "born"]),
        ("member_id", &["memberid", "mbrid", "membernumber", "subscriberid", "humanaid"]),
        ("join_date", &["joindate", "joined", "customersince"]),
        ("status", &["status", "policystatus", "customerstatus"]),
        ("current_coverage", &["currentcoverage", "coverage", "currentplan"]),
        ("notes", &["notes", "note", "comments"]),
        ("first_name", &["firstname", "first", "fname", "givenname"]),
        ("last_name", &["lastname", "last", "surname", "lname", "familyname"]),
    ];
    let mut out = HashMap::new();
    let mut used = HashSet::new();
    for (field, options) in names {
        let found = headers.iter().position(|h| {
            let plain: String = h.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
            options.contains(&plain.as_str())
        });
        if let Some(at) = found.filter(|at| used.insert(*at)) {
            out.insert((*field).to_owned(), at);
        }
    }
    // Separate parts say more than a whole name.
    if NAME_PARTS.iter().any(|p| out.contains_key(*p)) {
        out.remove("name");
    }
    out
}

/// Accepts 2026-04-12 and the US form 4/12/2026. A two digit year is refused, because it is a guess.
pub fn plain_date(text: &str) -> String {
    let parts: Vec<&str> = text.split('/').collect();
    if let [month, day, year] = parts[..]
        && year.len() == 4
        && let (Ok(y), Ok(m), Ok(d)) = (year.parse(), month.parse(), day.parse())
        && let Some(date) = NaiveDate::from_ymd_opt(y, m, d)
    {
        return date.to_string();
    }
    text.to_owned()
}

#[derive(Serialize, Debug)]
pub struct Skipped {
    row: usize,
    field: &'static str,
    reason: Reason,
}

#[derive(Serialize, Debug)]
pub struct Twin {
    row: usize,
    name: String,
    matches: Vec<Likely>,
}

#[derive(Serialize, Debug)]
pub struct Preview {
    headers: Vec<String>,
    /// The first data row, so the user can see what each column holds.
    sample: Vec<String>,
    mapping: HashMap<String, usize>,
    total: usize,
    ready: usize,
    duplicates: Vec<Twin>,
    skipped: Vec<Skipped>,
}

/// An earlier row of the same file has this prefix and its row number in place of an id.
const IN_FILE: &str = "row:";

fn plan(
    db: &Connection,
    text: &str,
    mapping: Option<HashMap<String, usize>>,
) -> Result<(Preview, Vec<(usize, Row)>)> {
    let records = parse(text)?;
    let headers = records[0].1.clone();
    let mapping = mapping.unwrap_or_else(|| guess(&headers));
    let known = |f: &str| FIELDS.contains(&f) || NAME_PARTS.contains(&f);
    if mapping.iter().any(|(field, at)| !known(field) || *at >= headers.len()) {
        return invalid("mapping", Reason::NotAllowed);
    }
    if mapping.contains_key("name") && NAME_PARTS.iter().any(|p| mapping.contains_key(*p)) {
        return invalid("mapping", Reason::NotAllowed);
    }
    let mut preview = Preview {
        sample: records[1].1.clone(),
        total: records.len() - 1,
        ready: 0,
        duplicates: vec![],
        skipped: vec![],
        headers,
        mapping,
    };
    let mut index = Index::load(db)?;
    let mut ready = vec![];
    for (number, record) in &records[1..] {
        let mut row = Row::new();
        for (field, at) in &preview.mapping {
            let value = record.get(*at).map(String::as_str).unwrap_or_default();
            let value = match field.as_str() {
                "birth_date" | "join_date" => plain_date(value),
                "status" => value.to_lowercase(),
                _ => value.to_owned(),
            };
            if !value.is_empty() {
                row.insert(field.clone(), value.into());
            }
        }
        match customers::check_new(&mut row).and_then(|()| customers::settle_names(&mut row, None)) {
            Ok(()) => {}
            Err(AppError::Invalid { field, reason }) => {
                preview.skipped.push(Skipped { row: *number, field, reason });
                continue;
            }
            Err(other) => return Err(other),
        }
        let matches = index.find(&row, None);
        index.add(&format!("{IN_FILE}{number}"), &row);
        if matches.is_empty() {
            preview.ready += 1;
        } else {
            let name = row["name"].as_str().unwrap_or_default().to_owned();
            preview.duplicates.push(Twin { row: *number, name, matches });
        }
        ready.push((*number, row));
    }
    Ok((preview, ready))
}

/// Adds every ready row, and the duplicates the user chose to add, in one undoable action.
pub fn import(
    db: &mut Connection,
    text: &str,
    mapping: HashMap<String, usize>,
    also: &[usize],
) -> Result<Receipt> {
    let (preview, rows) = plan(db, text, Some(mapping))?;
    let held: HashSet<usize> =
        preview.duplicates.iter().map(|d| d.row).filter(|r| !also.contains(r)).collect();
    let chosen: Vec<Row> = rows.into_iter().filter(|(n, _)| !held.contains(n)).map(|(_, r)| r).collect();
    if chosen.is_empty() {
        return invalid("file", Reason::Required);
    }
    let batch = Batch::begin(db, "Import customers")?;
    for row in chosen {
        customers::create(&batch, row)?;
    }
    batch.commit(None)
}

#[tauri::command]
pub async fn customer_csv_preview(
    shared: App<'_>,
    text: String,
    mapping: Option<HashMap<String, usize>>,
) -> Result<Preview> {
    read(&shared, move |db| plan(db, &text, mapping).map(|(p, _)| p)).await
}

#[tauri::command]
pub async fn customer_csv_import(
    shared: App<'_>,
    text: String,
    mapping: HashMap<String, usize>,
    also: Vec<usize>,
) -> Result<Receipt> {
    write(&shared, move |db| import(db, &text, mapping, &also)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{records::undo, row, vault::db::memory};
    use serde_json::Value;

    fn count(db: &Connection) -> u64 {
        crate::records::count(db, "SELECT count(*) FROM customer WHERE deleted_at IS NULL", []).unwrap()
    }

    #[test]
    fn cells_keep_quotes_commas_and_line_breaks() {
        let found = parse("\u{feff}a,b\r\n\"x, \"\"y\"\"\",\"one\ntwo\"\r\n\r\n 3 ,").unwrap();
        assert_eq!(found[1], (2, vec!["x, \"y\"".to_owned(), "one\ntwo".to_owned()]));
        assert_eq!(found[2], (4, vec!["3".to_owned(), String::new()]));
        assert_eq!(parse("a;b\n1;2").unwrap()[1].1, ["1", "2"]);
        for bad in ["", "only,header", "a\n\"open"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse(&"a\n".repeat(MAX_ROWS + 2)).is_err());
    }

    #[test]
    fn preview_guesses_columns_and_names_skipped_and_duplicate_rows() {
        let mut db = memory();
        customers::save(&mut db, None, row! { "name" => "Ruth", "email" => "r@e.co" }, None, None).unwrap();
        let text = "Full_Name,Mobile,E-mail,DOB,SSN\nAnn,555-010-0100,,4/12/1958,123456789\n,555-010-0101,,,\n\
                    Ruth A,,R@E.co,,\nBo,555 010 0100,,,\nCy,,bad@,,\nDi,,,1/2/58,";
        let (preview, rows) = plan(&db, text, None).unwrap();
        assert_eq!(preview.mapping["name"], 0);
        assert_eq!(preview.mapping["birth_date"], 3);
        assert_eq!(preview.mapping.len(), 4, "SSN is never read");
        assert_eq!((preview.total, preview.ready), (6, 1));
        let twins: Vec<_> = preview.duplicates.iter().map(|d| (d.row, d.matches[0].name.as_str())).collect();
        assert_eq!(twins, [(4, "Ruth"), (5, "Ann")]);
        let skipped: Vec<_> = preview.skipped.iter().map(|s| (s.row, s.field, s.reason)).collect();
        assert_eq!(
            skipped,
            [(3, "name", Reason::Required), (6, "email", Reason::Format), (7, "birth_date", Reason::Format)]
        );
        assert_eq!(rows[0].1["birth_date"], "1958-04-12");
        assert_eq!(count(&db), 1, "a preview writes nothing");
    }

    #[test]
    fn first_and_last_name_columns_take_the_place_of_a_whole_name() {
        let mut db = memory();
        let text = "Name,First Name,Surname\nX,Mary Ann,Van Der Berg\nY,,Abbott";
        let headers = parse(text).unwrap()[0].1.clone();
        let mapping = guess(&headers);
        assert_eq!(mapping.get("name"), None);
        assert_eq!((mapping["first_name"], mapping["last_name"]), (1, 2));
        let mut both = mapping.clone();
        both.insert("name".into(), 0);
        assert!(plan(&db, text, Some(both)).is_err(), "a whole name and its parts can't both be mapped");
        import(&mut db, text, mapping, &[]).unwrap();
        let people =
            crate::records::rows(&db, "SELECT first_name, last_name, name FROM customer ORDER BY name", [])
                .unwrap();
        let got: Vec<[Value; 3]> =
            people.iter().map(|r| ["first_name", "last_name", "name"].map(|f| r[f].clone())).collect();
        assert_eq!(
            got,
            [
                [Value::Null, Value::from("Abbott"), Value::from("Abbott")],
                ["Mary Ann", "Van Der Berg", "Mary Ann Van Der Berg"].map(Value::from),
            ]
        );
    }

    #[test]
    fn a_member_id_column_is_found_and_kept() {
        let mut db = memory();
        let text = "Name,Mbr ID\nAda Lark,H12345678";
        let mapping = guess(&parse(text).unwrap()[0].1);
        assert_eq!(mapping["member_id"], 1);
        import(&mut db, text, mapping, &[]).unwrap();
        let got = crate::records::rows(&db, "SELECT member_id FROM customer", []).unwrap();
        assert_eq!(got[0]["member_id"], "H12345678");
    }

    #[test]
    fn import_adds_ready_rows_and_chosen_duplicates_and_undoes_as_one() {
        let mut db = memory();
        customers::save(&mut db, None, row! { "name" => "Ruth", "email" => "r@e.co" }, None, None).unwrap();
        let text = "name,email,status\nAnn,,Prospect\nRuth,r@e.co,\nAlso Ruth,r@e.co,\n,x@y.co,";
        let mapping = guess(&parse(text).unwrap()[0].1);
        let receipt = import(&mut db, text, mapping.clone(), &[3]).unwrap();
        assert_eq!(count(&db), 3);
        let ann = &crate::records::rows(&db, "SELECT * FROM customer WHERE name = 'Ann'", []).unwrap()[0];
        assert_eq!((&ann["status"], &ann["permission"]), (&Value::from("prospect"), &Value::from("unknown")));
        undo(&mut db, &receipt.batch).unwrap();
        assert_eq!(count(&db), 1);
        let only = HashMap::from([("ssn".to_owned(), 0)]);
        assert!(import(&mut db, text, only, &[]).is_err());
    }
}
