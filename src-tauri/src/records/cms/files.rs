//! Imports the files CMS publishes for a plan year: the Landscape zip and, if given, the PBP benefits
//! zip. Either may also be a folder with the files already unzipped.
//!
//! `read` takes paths and writes nothing. `store` replaces one year in a single transaction. The opt-in
//! download hands its temporary files to the same two functions.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
    sync::atomic::Ordering,
};

use rusqlite::Connection;
use serde::Serialize;

use super::{
    Id,
    archive::{Archive, Refusal},
    figures::{self, FIGURES, Kind, Scope, Source, Value},
    landscape::{self, Landscape},
    text::Decoder,
};
use crate::{
    app::{App, LongWork, blocking},
    error::{AppError, Reason, Result, invalid},
    vault::attempts::now,
};

const YEARS: std::ops::RangeInclusive<i64> = 2000..=2100;
const SECTION_A: &str = "pbp_Section_A";
const KEY: [&str; 3] = ["pbp_a_hnumber", "pbp_a_plan_identifier", "segment_id"];
const EMPLOYER: &str = "pbp_a_eghp_yn";

/// How the files reached this Mac.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    File,
    Download,
}

impl Origin {
    fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Download => "download",
        }
    }
}

pub struct Input {
    pub path: PathBuf,
    /// The `Last-Modified` date of a download.
    pub last_modified: Option<String>,
}

pub struct Request {
    pub year: i64,
    pub landscape: Input,
    pub pbp: Option<Input>,
    pub origin: Origin,
    /// Two-digit state FIPS codes to keep, or every state. An iPhone keeps only the states where the
    /// agent's customers live (owner decision 8).
    pub states: Option<BTreeSet<String>>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// `landscape` or `pbp`.
    pub file: &'static str,
    /// `unreadable`, `too_large`, `unzips_too_large`, `unsafe_path`, `too_many_files`, `not_found`,
    /// `missing_columns`, `wrong_year` or `year_unknown`.
    pub reason: &'static str,
    /// The file Nura looked for, for `not_found`.
    pub expected: Option<&'static str>,
    /// The columns that are absent, for `missing_columns`.
    pub columns: Vec<String>,
    /// The plan year in the files, for `wrong_year`.
    pub year: Option<i64>,
}

impl Refused {
    fn new(file: &'static str, reason: &'static str) -> Self {
        Self { file, reason, expected: None, columns: vec![], year: None }
    }
}

fn refusal(file: &'static str, why: Refusal) -> Refused {
    Refused::new(
        file,
        match why {
            Refusal::Unreadable => "unreadable",
            Refusal::TooLarge => "too_large",
            Refusal::UnzipsTooLarge => "unzips_too_large",
            Refusal::UnsafePath => "unsafe_path",
            Refusal::TooManyFiles => "too_many_files",
        },
    )
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub file: &'static str,
    pub reason: &'static str,
    /// Landscape rows, PBP plans for `employer`, or PBP rows for `column_count`.
    pub count: u64,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Unmatched {
    pub state: String,
    pub county: String,
    pub rows: u64,
    pub territory: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub figure: &'static str,
    pub file: String,
    pub columns: Vec<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
    pub last_modified: Option<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct TypeCount {
    pub plan_type: String,
    pub plans: usize,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Preview {
    pub year: i64,
    /// The plan year the files are for, when it could be read.
    pub year_found: Option<i64>,
    /// From the Landscape file name, such as `202611`.
    pub release: Option<String>,
    pub files: Vec<FileInfo>,
    pub refused: Vec<Refused>,
    pub plans: usize,
    pub types: Vec<TypeCount>,
    pub snp_plans: usize,
    pub drug_plans: usize,
    pub counties: usize,
    pub plans_without_area: usize,
    pub left_out: Vec<LeftOut>,
    pub unmatched: Vec<Unmatched>,
    pub missing: Vec<Missing>,
    pub windows_1252: Vec<String>,
    /// Whether PBP files were given and read.
    pub pbp: bool,
    pub pbp_plans: usize,
    /// The plans in the dataset this would replace.
    pub replaces: u64,
    pub ready: bool,
}

pub struct Stored {
    pub value: Value,
    pub file: String,
    pub columns: String,
}

pub struct Plan {
    pub name: String,
    pub carrier: String,
    pub drug_plan: bool,
    pub plan_type: String,
    pub snp: Option<String>,
    pub parent: Option<String>,
    pub drugs: Option<bool>,
    pub in_pbp: bool,
    pub figures: Vec<(&'static str, Stored)>,
}

/// Everything read from the files, ready to store.
pub struct Parsed {
    pub preview: Preview,
    pub origin: Origin,
    pub plans: BTreeMap<Id, Plan>,
    pub areas: BTreeSet<(Id, String)>,
}

/// Rows of one PBP file for the plans being imported.
#[derive(Default)]
struct Table {
    name: String,
    rows: HashMap<(Id, String), HashMap<&'static str, String>>,
    repeated: BTreeSet<(Id, String)>,
    absent: BTreeSet<&'static str>,
    /// The file lacks the contract, plan or segment column.
    no_key: bool,
    /// Rows with a different number of columns than the header, which are left out.
    bad_rows: u64,
}

fn snp_type(text: &str) -> Option<String> {
    match text.trim() {
        "" => None,
        t if t.eq_ignore_ascii_case("Not Applicable") => None,
        "Dual-Eligible" => Some("D-SNP".into()),
        "Chronic or Disabling Condition" => Some("C-SNP".into()),
        "Institutional" => Some("I-SNP".into()),
        other => Some(other.to_owned()),
    }
}

/// A year in a name such as "PBP_Benefits_2027_dictionary.xlsx" or "pbp-benefits-2027.zip".
fn pbp_year(name: &str) -> Option<i64> {
    let lower = name.to_ascii_lowercase().replace('-', "_");
    let at = lower.find("pbp_benefits_")? + "pbp_benefits_".len();
    let digits: String = lower[at..].chars().take_while(char::is_ascii_digit).collect();
    (digits.len() == 4).then(|| digits.parse().ok()).flatten()
}

fn info(archive: &Archive, source: &Input) -> FileInfo {
    FileInfo {
        name: archive.name().to_owned(),
        size: archive.size(),
        last_modified: source.last_modified.clone(),
    }
}

/// Reads one tab-separated PBP file, keeping the wanted columns of the plans in `keep`.
fn table(
    archive: &mut Archive,
    name: &str,
    wanted: &[&'static str],
    only: Option<&'static str>,
    keep: &BTreeSet<Id>,
    decoder: &mut Decoder,
) -> std::result::Result<Table, ()> {
    let mut out = Table { name: name.to_owned(), ..Table::default() };
    let read = archive.read(name, |input| {
        let mut reader =
            csv::ReaderBuilder::new().delimiter(b'\t').quoting(false).flexible(true).from_reader(input);
        let headers: Vec<String> = match reader.byte_headers() {
            Ok(h) => h.iter().map(|b| decoder.text(name, b).to_ascii_lowercase()).collect(),
            Err(_) => return Err(()),
        };
        let position = |c: &str| headers.iter().position(|h| *h == c.to_ascii_lowercase());
        let Some(key) = KEY.iter().map(|c| position(c)).collect::<Option<Vec<_>>>() else {
            out.absent.extend(wanted);
            out.no_key = true;
            return Ok(());
        };
        let only_at = only.and_then(&position);
        let columns: Vec<(&'static str, usize)> = wanted
            .iter()
            .filter_map(|c| match position(c) {
                Some(at) => Some((*c, at)),
                None => {
                    out.absent.insert(*c);
                    None
                }
            })
            .collect();
        let mut record = csv::ByteRecord::new();
        loop {
            match reader.read_byte_record(&mut record) {
                Ok(false) => return Ok(()),
                Ok(true) => {}
                Err(_) => return Err(()),
            }
            if record.len() != headers.len() {
                out.bad_rows += 1;
                continue;
            }
            decoder.check(name, record.as_slice());
            let mut part = |at: usize| decoder.text(name, &record[at]);
            let (contract, plan, segment) = (part(key[0]), part(key[1]), part(key[2]));
            let Some(id) = landscape::id(&contract, &plan, &segment) else { continue };
            if !keep.contains(&id) {
                continue;
            }
            let which = only_at.map(&mut part).unwrap_or_default();
            let values = columns.iter().map(|(c, at)| (*c, part(*at))).collect();
            let at = (id, which);
            if out.rows.insert(at.clone(), values).is_some() {
                out.repeated.insert(at);
            }
        }
    });
    match read {
        Ok(Ok(())) => Ok(out),
        _ => Err(()),
    }
}

/// Reads the Landscape file and the PBP files. Nothing is written.
pub fn read(request: &Request) -> Parsed {
    let year = request.year;
    let mut preview = Preview { year, ..Preview::default() };
    let parsed = |preview: Preview| Parsed {
        preview,
        origin: request.origin,
        plans: BTreeMap::new(),
        areas: BTreeSet::new(),
    };
    let mut decoder = Decoder::default();

    // Both are opened and checked before anything in either is read.
    let mut land = match Archive::open(&request.landscape.path) {
        Ok(a) => Some(a),
        Err(why) => {
            preview.refused.push(refusal("landscape", why));
            None
        }
    };
    let mut pbp = match &request.pbp {
        None => None,
        Some(source) => match Archive::open(&source.path) {
            Ok(a) => Some(a),
            Err(why) => {
                preview.refused.push(refusal("pbp", why));
                None
            }
        },
    };
    let csv_name = land.as_ref().and_then(|a| {
        a.find(|n| n.ends_with(".csv") && n.contains("landscape")).or_else(|| a.find(|n| n.ends_with(".csv")))
    });
    if let Some(a) = &land {
        preview.files.push(info(a, &request.landscape));
        if csv_name.is_none() {
            preview
                .refused
                .push(Refused { expected: Some("landscape_csv"), ..Refused::new("landscape", "not_found") });
        }
    }
    let section_a = pbp.as_ref().and_then(|a| a.named(&format!("{SECTION_A}.txt")));
    if let (Some(a), Some(source)) = (&pbp, &request.pbp) {
        preview.files.push(info(a, source));
        if section_a.is_none() {
            preview
                .refused
                .push(Refused { expected: Some("pbp_Section_A.txt"), ..Refused::new("pbp", "not_found") });
        }
        // PBP rows carry no year, and plan IDs often stay the same from one year to the next, so a
        // file whose names give no year could hold last year's figures.
        let found = a.file_names().find_map(pbp_year).or_else(|| pbp_year(a.name()));
        match found {
            Some(f) if f != year => {
                preview.refused.push(Refused { year: found, ..Refused::new("pbp", "wrong_year") });
            }
            None if section_a.is_some() => preview.refused.push(Refused::new("pbp", "year_unknown")),
            None => {}
            Some(_) => {}
        }
    }
    if let (Some(a), Some(name)) = (&land, &csv_name) {
        let (found, release) = landscape::name_parts(name);
        let found = found.or_else(|| landscape::name_parts(a.name()).0);
        preview.release = release.or_else(|| landscape::name_parts(a.name()).1);
        if found.is_some_and(|f| f != year) {
            preview.year_found = found;
            preview.refused.push(Refused { year: found, ..Refused::new("landscape", "wrong_year") });
        }
    }
    if !preview.refused.is_empty() {
        return parsed(preview);
    }
    let (Some(land), Some(csv_name)) = (land.as_mut(), csv_name) else { return parsed(preview) };

    let read = land.read(&csv_name, |input| landscape::read(input, &csv_name, year, &mut decoder));
    let mut found: Landscape = match read {
        Ok(found) if !found.broken => found,
        _ => {
            preview.refused.push(Refused::new("landscape", "unreadable"));
            return parsed(preview);
        }
    };
    preview.year_found = found.year_found;
    if !found.missing.is_empty() {
        let columns = found.missing.iter().map(|c| (*c).to_owned()).collect();
        preview.refused.push(Refused { columns, ..Refused::new("landscape", "missing_columns") });
        return parsed(preview);
    }
    if found.year_found.is_some_and(|f| f != year) {
        preview.refused.push(Refused { year: found.year_found, ..Refused::new("landscape", "wrong_year") });
        return parsed(preview);
    }

    // Only the plans sold in the chosen states, before the PBP files are read, so those keep fewer rows.
    if let Some(states) = &request.states {
        found.areas.retain(|(_, county)| county.get(..2).is_some_and(|state| states.contains(state)));
        let sold: BTreeSet<&Id> = found.areas.iter().map(|(id, _)| id).collect();
        found.plans.retain(|id, _| sold.contains(id));
        found.unmatched.clear();
    }

    // PBP: which plans it has, and which of them are for employers only.
    let mut in_pbp = BTreeSet::new();
    let mut tables: HashMap<&'static str, Table> = HashMap::new();
    if let (Some(pbp), Some(section_a)) = (pbp.as_mut(), section_a) {
        let keep: BTreeSet<Id> = found.plans.keys().cloned().collect();
        let Ok(a) = table(pbp, &section_a, &[EMPLOYER], None, &keep, &mut decoder) else {
            preview.refused.push(Refused::new("pbp", "unreadable"));
            return parsed(preview);
        };
        if a.no_key {
            let columns = KEY.iter().map(|c| (*c).to_owned()).collect();
            preview.refused.push(Refused { columns, ..Refused::new("pbp", "missing_columns") });
            return parsed(preview);
        }
        let employers: Vec<Id> = a
            .rows
            .iter()
            .filter(|(_, v)| v.get(EMPLOYER).is_some_and(|e| e == "1"))
            .map(|((id, _), _)| id.clone())
            .collect();
        for id in &employers {
            found.plans.remove(id);
        }
        found.areas.retain(|(id, _)| !employers.contains(id));
        if !employers.is_empty() {
            preview.left_out.push(LeftOut { file: "pbp", reason: "employer", count: employers.len() as u64 });
        }
        let mut bad_rows = a.bad_rows;
        in_pbp = a.rows.keys().map(|(id, _)| id.clone()).filter(|id| found.plans.contains_key(id)).collect();
        for file in figures::pbp_files() {
            let mut wanted: Vec<&'static str> = vec![];
            let mut only = None;
            for figure in FIGURES.iter().filter(|f| f.source == Source::Pbp(file)) {
                for column in figure.columns {
                    if !wanted.contains(column) {
                        wanted.push(column);
                    }
                }
                only = only.or(figure.only.map(|(c, _)| c));
            }
            for (_, columns) in FIGURES.iter().filter_map(|f| f.extra).filter(|(f, _)| *f == file) {
                for column in columns {
                    if !wanted.contains(column) {
                        wanted.push(column);
                    }
                }
            }
            wanted.extend(only);
            let entry = match pbp.named(&format!("{file}.txt")) {
                Some(entry) => match table(pbp, &entry, &wanted, only, &in_pbp, &mut decoder) {
                    Ok(t) => t,
                    Err(()) => {
                        preview.refused.push(Refused::new("pbp", "unreadable"));
                        return parsed(preview);
                    }
                },
                None => Table {
                    name: format!("{file}.txt"),
                    absent: wanted.into_iter().collect(),
                    ..Table::default()
                },
            };
            bad_rows += entry.bad_rows;
            tables.insert(file, entry);
        }
        if bad_rows > 0 {
            preview.left_out.push(LeftOut { file: "pbp", reason: "column_count", count: bad_rows });
        }
    }

    // Figure columns that are missing make that figure unknown for every plan.
    for figure in FIGURES {
        let (file, absent): (String, Vec<String>) = match figure.source {
            Source::Landscape => (
                csv_name.clone(),
                figure
                    .columns
                    .iter()
                    .filter(|c| found.absent.contains(*c))
                    .map(|c| (*c).to_owned())
                    .collect(),
            ),
            Source::Pbp(file) => match tables.get(file) {
                Some(t) => (
                    t.name.clone(),
                    figure
                        .columns
                        .iter()
                        .chain(figure.only.iter().map(|(c, _)| c))
                        .filter(|c| t.absent.contains(*c))
                        .map(|c| (*c).to_owned())
                        .collect(),
                ),
                None => continue,
            },
        };
        if !absent.is_empty() {
            preview.missing.push(Missing { figure: figure.key, file, columns: absent });
        }
    }

    let mut plans = BTreeMap::new();
    for (id, plan) in &found.plans {
        let drug_plan = plan.drug_plan();
        let no_drugs = plan.get(figures::DRUGS).eq_ignore_ascii_case("No");
        let mut stored = vec![];
        for figure in FIGURES {
            if figure.scope == Scope::Medical && drug_plan {
                continue;
            }
            let missing = preview.missing.iter().any(|m| m.figure == figure.key);
            let (file, value) = match figure.source {
                _ if figure.scope == Scope::Drug && no_drugs => {
                    stored.push((
                        figure.key,
                        Stored {
                            value: Value::not_covered(),
                            file: csv_name.clone(),
                            columns: figures::DRUGS.into(),
                        },
                    ));
                    continue;
                }
                Source::Landscape => {
                    let value = if missing {
                        Value::unknown("column_missing")
                    } else if figure.columns.iter().any(|c| plan.conflicts.contains(c)) {
                        Value::unknown("differs_by_county")
                    } else {
                        (figure.read)(&|c: &str| plan.get(c))
                    };
                    (csv_name.clone(), value)
                }
                Source::Pbp(file) => {
                    let table = tables.get(file);
                    let name = table.map_or_else(|| format!("{file}.txt"), |t| t.name.clone());
                    let which = figure.only.map(|(_, v)| v.to_owned()).unwrap_or_default();
                    let at = (id.clone(), which);
                    let value = match table {
                        None => Value::unknown("no_pbp"),
                        Some(_) if !in_pbp.contains(id) => Value::unknown("not_in_pbp"),
                        Some(_) if missing => Value::unknown("column_missing"),
                        Some(t) if t.repeated.contains(&at) => Value::unknown("repeated"),
                        Some(t) => match t.rows.get(&at) {
                            None => Value::unknown("not_in_file"),
                            Some(row) => {
                                // A second file's columns of the same plan, read as part of the row.
                                let extra = figure
                                    .extra
                                    .and_then(|(f, _)| tables.get(f))
                                    .and_then(|t| t.rows.get(&(id.clone(), String::new())));
                                (figure.read)(&|c: &str| {
                                    row.get(c)
                                        .or_else(|| extra.and_then(|e| e.get(c)))
                                        .map_or("", String::as_str)
                                })
                            }
                        },
                    };
                    let name = match figure.extra {
                        Some((f, _)) if value.note == Some("shared_with_other_benefits") => {
                            format!("{name}, {f}.txt")
                        }
                        _ => name,
                    };
                    (name, value)
                }
            };
            stored.push((figure.key, Stored { value, file, columns: figure.columns.join(", ") }));
        }
        plans.insert(
            id.clone(),
            Plan {
                name: plan.get(landscape::NAME).to_owned(),
                carrier: plan.get(landscape::CARRIER).to_owned(),
                drug_plan,
                plan_type: plan.get(landscape::TYPE).to_owned(),
                snp: snp_type(plan.get(landscape::SNP)),
                parent: Some(plan.get(landscape::PARENT).to_owned()).filter(|p| !p.is_empty()),
                drugs: match landscape::yes_no(plan.get(figures::DRUGS)).kind {
                    Kind::Yes => Some(true),
                    Kind::No => Some(false),
                    _ => None,
                },
                in_pbp: in_pbp.contains(id),
                figures: stored,
            },
        );
    }

    let mut types: BTreeMap<&str, usize> = BTreeMap::new();
    for plan in plans.values() {
        *types.entry(&plan.plan_type).or_default() += 1;
    }
    let with_area: BTreeSet<&Id> = found.areas.iter().map(|(id, _)| id).collect();
    preview.types = types.into_iter().map(|(t, n)| TypeCount { plan_type: t.to_owned(), plans: n }).collect();
    preview.plans = plans.len();
    preview.snp_plans = plans.values().filter(|p| p.snp.is_some()).count();
    preview.drug_plans = plans.values().filter(|p| p.drug_plan).count();
    preview.counties = found.areas.iter().map(|(_, c)| c).collect::<BTreeSet<_>>().len();
    preview.plans_without_area = plans.keys().filter(|id| !with_area.contains(id)).count();
    let mut left_out: Vec<LeftOut> =
        found.left_out.iter().map(|(reason, n)| LeftOut { file: "landscape", reason, count: *n }).collect();
    left_out.append(&mut preview.left_out);
    preview.left_out = left_out;
    preview.unmatched = found
        .unmatched
        .into_iter()
        .map(|((state, county), (rows, territory))| Unmatched { state, county, rows, territory })
        .collect();
    preview.windows_1252 = decoder.windows_1252.into_iter().collect();
    preview.pbp = !tables.is_empty();
    preview.pbp_plans = in_pbp.len();
    preview.ready = preview.refused.is_empty() && !plans.is_empty();
    Parsed { preview, origin: request.origin, plans, areas: found.areas }
}

/// The preview with the size of the dataset it would replace.
pub fn preview(db: &Connection, parsed: &Parsed) -> Result<Preview> {
    let mut preview = parsed.preview.clone();
    preview.replaces =
        crate::records::count(db, "SELECT count(*) FROM cms_plan WHERE plan_year = ?1", [preview.year])?;
    Ok(preview)
}

/// Replaces the year's dataset in one transaction. Any failure leaves the earlier one complete.
pub fn store(db: &mut Connection, parsed: &Parsed) -> Result<Preview> {
    let summary = preview(db, parsed)?;
    if !summary.ready {
        return invalid("files", Reason::Format);
    }
    if !YEARS.contains(&summary.year) {
        return invalid("plan_year", Reason::Format);
    }
    let year = summary.year;
    let source = summary.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ");
    let files = serde_json::to_string(&summary.files).map_err(|_| AppError::Storage)?;
    let tx = db.transaction()?;
    tx.execute("DELETE FROM cms_dataset WHERE plan_year = ?1", [year])?;
    tx.execute(
        "INSERT INTO cms_dataset (plan_year, source, release, imported_at, origin, files, pbp)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        (year, source, &summary.release, now() as i64, parsed.origin.as_str(), files, summary.pbp),
    )?;
    {
        let mut plan = tx.prepare("INSERT INTO cms_plan VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
        let mut detail =
            tx.prepare("INSERT INTO cms_plan_detail VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")?;
        let mut figure = tx.prepare(
            "INSERT INTO cms_figure VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        )?;
        for ((c, p, s), row) in &parsed.plans {
            let premium = row
                .figures
                .iter()
                .find(|(key, _)| *key == "premium_total")
                .and_then(|(_, f)| (f.value.kind == Kind::Amount).then_some(f.value.low).flatten());
            let kind = if row.drug_plan { "drug" } else { "advantage" };
            plan.execute((year, c, p, s, &row.name, &row.carrier, kind, premium))?;
            detail.execute((year, c, p, s, &row.plan_type, &row.snp, &row.parent, row.drugs, row.in_pbp))?;
            for (key, f) in &row.figures {
                let v = &f.value;
                figure.execute(rusqlite::params![
                    year,
                    c,
                    p,
                    s,
                    key,
                    v.kind.as_str(),
                    v.low,
                    v.high,
                    v.per,
                    v.days,
                    v.note,
                    f.file,
                    f.columns
                ])?;
            }
        }
        let mut area = tx.prepare("INSERT INTO cms_area VALUES (?1, ?2, ?3, ?4, ?5)")?;
        for ((c, p, s), county) in &parsed.areas {
            area.execute((year, c, p, s, county))?;
        }
    }
    tx.commit()?;
    Ok(summary)
}

pub const MIGRATION: &str = "
CREATE TABLE cms_plan_detail (
    plan_year INTEGER NOT NULL REFERENCES cms_dataset ON DELETE CASCADE, contract TEXT NOT NULL, plan TEXT NOT NULL, segment TEXT NOT NULL,
    plan_type TEXT NOT NULL, snp_type TEXT, parent TEXT, drugs INTEGER, pbp INTEGER NOT NULL,
    PRIMARY KEY (plan_year, contract, plan, segment)
) STRICT, WITHOUT ROWID;
CREATE TABLE cms_figure (
    plan_year INTEGER NOT NULL REFERENCES cms_dataset ON DELETE CASCADE, contract TEXT NOT NULL, plan TEXT NOT NULL, segment TEXT NOT NULL,
    figure TEXT NOT NULL, kind TEXT NOT NULL, low INTEGER, high INTEGER, per TEXT, days TEXT, note TEXT,
    source_file TEXT NOT NULL, source_columns TEXT NOT NULL,
    PRIMARY KEY (plan_year, contract, plan, segment, figure)
) STRICT, WITHOUT ROWID;
ALTER TABLE cms_dataset ADD COLUMN origin TEXT NOT NULL DEFAULT 'csv';
ALTER TABLE cms_dataset ADD COLUMN files TEXT NOT NULL DEFAULT '[]';
ALTER TABLE cms_dataset ADD COLUMN pbp INTEGER NOT NULL DEFAULT 0;
INSERT OR IGNORE INTO setting VALUES ('cms_download', '0');";

/// Reads and stores in one step, for the download, which holds no lock while it waits.
#[allow(dead_code)] // The opt-in download calls it.
pub fn import(db: &mut Connection, request: &Request) -> Result<Preview> {
    store(db, &read(request))
}

#[derive(Serialize)]
pub struct Chosen {
    token: String,
    name: String,
    folder: bool,
}

/// Asks for a zip, a CSV or a folder in a native panel. The window gets a token, never the path.
#[tauri::command]
pub async fn cms_files_pick(app: tauri::AppHandle, shared: App<'_>, folder: bool) -> Result<Option<Chosen>> {
    use tauri_plugin_dialog::DialogExt;
    blocking(&shared, move |s, _| {
        s.vault().require_open()?;
        let (send, receive) = std::sync::mpsc::channel();
        let panel = app.dialog().file();
        if folder {
            // iOS has no folder panel, so it imports a zip only (spec, Mac-only feature replacements).
            #[cfg(desktop)]
            panel.pick_folder(move |p| drop(send.send(p)));
            #[cfg(mobile)]
            drop((panel, send.send(None)));
        } else {
            // iOS takes a zip only (spec, Mac-only feature replacements).
            let kinds: &[&str] = if cfg!(target_os = "ios") { &["zip"] } else { &["zip", "csv"] };
            panel.add_filter("CMS files", kinds).pick_file(move |p| drop(send.send(p)));
        }
        let Some(path) = receive.recv().ok().flatten() else { return Ok(None) };
        let path = path.into_path().map_err(|_| AppError::Storage)?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let token = uuid::Uuid::new_v4().to_string();
        let mut vault = s.vault();
        let (_, _, desk) = vault.workspace()?;
        desk.cms_files.insert(token.clone(), path);
        Ok(Some(Chosen { token, name, folder }))
    })
    .await
}

fn picked(s: &crate::app::Shared, token: &str) -> Result<Input> {
    let mut vault = s.vault();
    let (_, _, desk) = vault.workspace()?;
    let path = desk.cms_files.get(token).ok_or(AppError::NotFound)?.clone();
    Ok(Input { path, last_modified: None })
}

fn run(
    s: &crate::app::Shared,
    epoch: u64,
    year: i64,
    landscape: &str,
    pbp: Option<&str>,
    save: bool,
) -> Result<Preview> {
    if !YEARS.contains(&year) {
        return invalid("plan_year", Reason::Format);
    }
    let request = Request {
        year,
        landscape: picked(s, landscape)?,
        pbp: pbp.map(|t| picked(s, t)).transpose()?,
        origin: Origin::File,
        states: None,
    };
    // Reading takes seconds, so the vault stays free meanwhile and idle lock waits for it.
    let _long = LongWork::begin();
    let parsed = read(&request);
    let mut vault = s.vault();
    if s.epoch.load(Ordering::SeqCst) != epoch {
        return Err(AppError::Locked);
    }
    let db = vault.require_open_mut()?;
    if !save {
        return preview(db, &parsed);
    }
    let done = store(db, &parsed)?;
    // Files hold every state, so the year is no longer limited to some.
    super::download::set_scope(db, year, None)?;
    crate::reminders::sync(db, false);
    Ok(done)
}

#[tauri::command]
pub async fn cms_files_preview(
    shared: App<'_>,
    year: i64,
    landscape: String,
    pbp: Option<String>,
) -> Result<Preview> {
    blocking(&shared, move |s, epoch| run(s, epoch, year, &landscape, pbp.as_deref(), false)).await
}

#[tauri::command]
pub async fn cms_files_import(
    shared: App<'_>,
    year: i64,
    landscape: String,
    pbp: Option<String>,
) -> Result<Preview> {
    blocking(&shared, move |s, epoch| run(s, epoch, year, &landscape, pbp.as_deref(), true)).await
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{
        records::{
            cms::{
                archive::tests::zip_of,
                landscape::tests::{HEADER, line},
            },
            count, matching, rows, today,
        },
        vault::db::memory,
    };

    const KEYS: &str = "pbp_a_hnumber\tpbp_a_plan_identifier\tsegment_id\tpbp_a_ben_cov\tpbp_a_plan_type\torgtype\tbid_id\tversion";

    fn fees() -> (&'static str, &'static str, &'static str, &'static str, &'static str) {
        ("$615.00 ", "$12.00 ", "$0.00 ", "$12.00 ", "$5,900.00 ")
    }

    /// Three plans in two Ohio counties, a drug plan for the whole state, an employer plan that only
    /// PBP marks, and a county that matches nothing.
    fn landscape_csv() -> String {
        let ma = |county, id, name| {
            line("2027", "MA-PD", "OH", county, id, name, "HMO", "Not Applicable", "Yes", fees(), "4.0")
        };
        let mut text = HEADER.to_owned();
        text += &ma("Warren", ("H0001", "001", "0"), "Example Gold (HMO)");
        text += &ma("Hamilton", ("H0001", "001", "0"), "Example Gold (HMO)");
        text += &ma("Nowhere", ("H0001", "001", "0"), "Example Gold (HMO)");
        text += &line(
            "2027",
            "MA",
            "OH",
            "Warren",
            ("H0001", "002", "0"),
            "Example Basic (PPO)",
            "PPO",
            "Not Applicable",
            "No",
            ("Not Applicable", "Not Applicable", "$13.00 ", "Not Applicable", "$6,700.00 "),
            "3.5",
        );
        text += &line(
            "2027",
            "SNP",
            "OH",
            "Warren",
            ("H0002", "001", "0"),
            "Example Duo",
            "HMO D-SNP",
            "Dual-Eligible",
            "Yes",
            fees(),
            "Plan Too New To Be Measured",
        );
        text += &ma("Warren", ("H0003", "001", "0"), "Example Group");
        text += &line(
            "2027",
            "PDP",
            "OH",
            "All Counties",
            ("S0001", "001", "0"),
            "Example Rx",
            "PDP",
            "Not Applicable",
            "Yes",
            ("$615.00 ", "$30.00 ", "Not Applicable", "Not Applicable", "Not Applicable"),
            "3.5",
        );
        text
    }

    fn pbp_files() -> Vec<(String, Vec<u8>)> {
        let plans = ["H0001\t001\t0", "H0001\t002\t0", "H0002\t001\t0"];
        let file = |head: &str, rows: &[String]| {
            let mut text = format!("{KEYS}\t{head}\r\n");
            for row in rows {
                text += &format!("{row}\r\n");
            }
            text.into_bytes()
        };
        let each =
            |tail: &str| plans.iter().map(|p| format!("{p}\t1\t01\t01\tX\t1\t{tail}")).collect::<Vec<_>>();
        let mut a = format!("{KEYS}\tpbp_a_org_marketing_name\tpbp_a_eghp_yn\r\n").into_bytes();
        for p in plans {
            a.extend(format!("{p}\t1\t01\t01\tX\t1\tExample").as_bytes());
            a.extend(b"\x92s Health\t2\r\n");
        }
        a.extend(b"H0003\t001\t0\t1\t01\t01\tX\t1\tExample Group\t1\r\nS0001\t001\t0\t\t29\t\tX\t1\tExample Rx\t2\r\n");
        vec![
            ("pbp_Section_A.txt".into(), a),
            (
                "pbp_Section_D.txt".into(),
                file(
                    "pbp_d_inn_deduct_yn\tpbp_d_inn_deduct_partb_yn\tpbp_d_inn_deduct_amt\tpbp_d_comb_deduct_yn\tpbp_d_comb_deduct_partb_yn\tpbp_d_comb_deduct_amt\tpbp_d_ann_deduct_yn\tpbp_d_ann_deduct_amt_type\tpbp_d_ann_deduct_amt\tpbp_d_mco_pay_reduct_yn\tpbp_d_mco_pay_reduct_amt",
                    &each("1\t2\t250.00\t\t\t\t\t\t\t2\t"),
                ),
            ),
            (
                "pbp_b7_health_prof.txt".into(),
                file(
                    "pbp_b7a_copay_yn\tpbp_b7a_copay_amt_mc_min\tpbp_b7a_copay_amt_mc_max\tpbp_b7a_coins_yn\tpbp_b7a_coins_pct_mc_min\tpbp_b7a_coins_pct_mc_max",
                    &each("1\t0.00\t0.00\t2\t\t"),
                ),
            ),
            (
                "pbp_mrx.txt".into(),
                file(
                    "mrx_drug_ben_yn\tmrx_benefit_type\tmrx_alt_ded_charge\tmrx_alt_ded_amount",
                    &each("1\t4\t2\t615.00"),
                ),
            ),
            (
                "pbp_mrx_tier.txt".into(),
                file(
                    "mrx_tier_id\tmrx_tier_rspfd_copay_1m\tmrx_tier_rspfd_coins_1m\tmrx_tier_rstd_copay_1m\tmrx_tier_rstd_coins_1m",
                    &[each("1\t0.00\t\t5.00\t"), each("3\t\t\t47.00\t")].concat(),
                ),
            ),
            ("PBP_Benefits_2027_dictionary.xlsx".into(), b"not read".to_vec()),
        ]
    }

    fn zips(dir: &Path, landscape: &str, pbp: Option<&[(String, Vec<u8>)]>) -> Request {
        let land = dir.join("CY2027_Landscape_202611.zip");
        zip_of(
            &land,
            &[
                ("CY2027_Landscape_202611/CY2027_Landscape_202611.csv", landscape.as_bytes()),
                ("CY2027_Landscape_202611/readme.txt", b"x"),
            ],
        );
        let pbp = pbp.map(|files| {
            let path = dir.join("pbp-benefits-2027.zip");
            let list: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
            zip_of(&path, &list);
            Input { path, last_modified: None }
        });
        Request {
            year: 2027,
            landscape: Input { path: land, last_modified: None },
            pbp,
            origin: Origin::File,
            states: None,
        }
    }

    fn figure(db: &Connection, plan: &str, key: &str) -> serde_json::Value {
        let (c, p) = plan.split_once('-').unwrap();
        let found = rows(
            db,
            "SELECT kind, low, high, per, days, note, source_file, source_columns FROM cms_figure
             WHERE plan_year = 2027 AND contract = ?1 AND plan = ?2 AND segment = '000' AND figure = ?3",
            (c, p, key),
        )
        .unwrap();
        found.into_iter().next().map_or(serde_json::Value::Null, serde_json::Value::Object)
    }

    #[test]
    fn both_zips_import_plans_counties_and_figures_with_sources() {
        let dir = tempfile::tempdir().unwrap();
        let request = zips(dir.path(), &landscape_csv(), Some(&pbp_files()));
        let mut db = memory();
        let p = preview(&db, &read(&request)).unwrap();
        assert!(p.ready && p.refused.is_empty(), "{p:?}");
        assert_eq!(count(&db, "SELECT count(*) FROM cms_plan", []).unwrap(), 0, "a preview writes nothing");
        assert_eq!((p.year_found, p.release.as_deref()), (Some(2027), Some("202611")));
        assert_eq!((p.plans, p.snp_plans, p.drug_plans, p.pbp, p.pbp_plans), (4, 1, 1, true, 4));
        let types: Vec<_> = p.types.iter().map(|t| (t.plan_type.as_str(), t.plans)).collect();
        assert_eq!(types, [("HMO", 1), ("HMO D-SNP", 1), ("PDP", 1), ("PPO", 1)]);
        assert_eq!(p.left_out, [LeftOut { file: "pbp", reason: "employer", count: 1 }]);
        assert_eq!(
            p.unmatched,
            [Unmatched { state: "OH".into(), county: "Nowhere".into(), rows: 1, territory: false }]
        );
        assert_eq!(p.windows_1252, ["pbp_Section_A.txt"]);
        assert_eq!(
            p.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["CY2027_Landscape_202611.zip", "pbp-benefits-2027.zip"]
        );
        let missing: Vec<_> = p.missing.iter().map(|m| m.figure).collect();
        assert!(
            missing.contains(&"copay_specialist")
                && missing.contains(&"dental_max")
                && !missing.contains(&"copay_pcp")
        );
        let dental = p.missing.iter().find(|m| m.figure == "dental_max").unwrap();
        assert_eq!(dental.file, "pbp_b16_dental.txt");
        assert!(dental.columns.contains(&"pbp_b16b_maxplan_pv_yn".to_owned()));

        import(&mut db, &request).unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM cms_plan", []).unwrap(), 4);
        assert_eq!(count(&db, "SELECT count(*) FROM cms_plan WHERE contract = 'H0003'", []).unwrap(), 0);
        let gold = figure(&db, "H0001-001", "premium_total");
        assert_eq!((gold["kind"].as_str(), gold["low"].as_i64()), (Some("amount"), Some(1200)));
        assert_eq!(gold["source_file"], "CY2027_Landscape_202611.csv");
        assert_eq!(figure(&db, "H0001-001", "deductible")["low"], 25_000);
        assert_eq!(figure(&db, "H0001-001", "deductible")["source_file"], "pbp_Section_D.txt");
        assert_eq!(figure(&db, "H0001-001", "part_b_reduction")["kind"], "none");
        assert_eq!(figure(&db, "H0001-001", "copay_pcp")["low"], 0);
        assert_eq!(figure(&db, "H0001-001", "tier_3")["note"], "standard_retail");
        assert_eq!(figure(&db, "H0001-001", "tier_2")["note"], "not_in_file");
        assert_eq!(figure(&db, "H0001-001", "dental_max")["note"], "column_missing");
        assert_eq!(figure(&db, "H0001-001", "drug_deductible")["low"], 61_500);
        assert_eq!(figure(&db, "H0001-002", "tier_1")["kind"], "not_covered", "no drug coverage");
        assert_eq!(figure(&db, "H0001-002", "premium_total")["low"], 1300);
        assert_eq!(figure(&db, "H0001-002", "part_d_deductible")["kind"], "none", "Not Applicable");
        assert_eq!(figure(&db, "H0002-001", "stars_overall")["note"], "too_new");
        assert_eq!(
            figure(&db, "S0001-001", "deductible"),
            serde_json::Value::Null,
            "a drug plan has no medical figures"
        );
        assert_eq!(figure(&db, "S0001-001", "premium_total")["low"], 3000);
        assert_eq!(figure(&db, "S0001-001", "tier_1")["note"], "not_in_file");
        let detail = rows(&db, "SELECT * FROM cms_plan_detail WHERE contract = 'H0002'", []).unwrap();
        assert_eq!((detail[0]["snp_type"].as_str(), detail[0]["pbp"].as_i64()), (Some("D-SNP"), Some(1)));
        assert_eq!(count(&db, "SELECT count(*) FROM cms_area WHERE contract = 'S0001'", []).unwrap(), 88);
        assert_eq!(
            count(&db, "SELECT count(*) FROM cms_area WHERE contract = 'H0001' AND plan = '001'", [])
                .unwrap(),
            2
        );
        let set = matching::dataset(&db, 2027, today()).unwrap().unwrap();
        assert_eq!((set.release.as_deref(), set.origin.as_str(), set.pbp), (Some("202611"), "file", true));
        assert_eq!(set.source, "CY2027_Landscape_202611.zip, pbp-benefits-2027.zip");
        assert_eq!(set.files[0]["name"], "CY2027_Landscape_202611.zip");
        assert_eq!(preview(&db, &read(&request)).unwrap().replaces, 4);
    }

    #[test]
    fn a_windows_1252_plan_name_is_stored_with_its_apostrophe() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = HEADER.as_bytes().to_vec();
        let row = line(
            "2027",
            "MA",
            "OH",
            "Warren",
            ("H0001", "001", "0"),
            "Example@s Plan",
            "HMO",
            "Not Applicable",
            "No",
            fees(),
            "4.0",
        );
        let (before, after) = row.split_once('@').unwrap();
        bytes.extend(before.as_bytes());
        bytes.push(0x92);
        bytes.extend(after.as_bytes());
        let path = dir.path().join("CY2027_Landscape_202611.csv");
        std::fs::write(&path, &bytes).unwrap();
        let request = Request {
            year: 2027,
            landscape: Input { path, last_modified: None },
            pbp: None,
            origin: Origin::File,
            states: None,
        };
        let mut db = memory();
        let p = import(&mut db, &request).unwrap();
        assert_eq!(p.windows_1252, ["CY2027_Landscape_202611.csv"]);
        let name = rows(&db, "SELECT name FROM cms_plan", []).unwrap()[0]["name"].clone();
        assert_eq!(name, "Example\u{2019}s Plan");
    }

    #[test]
    fn landscape_alone_imports_with_every_pbp_figure_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = memory();
        let p = import(&mut db, &zips(dir.path(), &landscape_csv(), None)).unwrap();
        assert!(!p.pbp && p.missing.is_empty());
        assert_eq!(p.plans, 5, "without PBP nothing marks the employer plan");
        assert_eq!(figure(&db, "H0001-001", "copay_pcp")["note"], "no_pbp");
        assert_eq!(figure(&db, "H0001-001", "moop_in")["low"], 590_000);
        assert!(!matching::dataset(&db, 2027, today()).unwrap().unwrap().pbp);
    }

    #[test]
    fn files_for_another_year_import_nothing_and_name_the_year() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = memory();
        let mut request = zips(dir.path(), &landscape_csv(), Some(&pbp_files()));
        request.year = 2026;
        let p = read(&request).preview;
        assert!(!p.ready);
        assert_eq!(p.year_found, Some(2027));
        let reasons: Vec<_> = p.refused.iter().map(|r| (r.file, r.reason, r.year)).collect();
        assert_eq!(reasons, [("pbp", "wrong_year", Some(2027)), ("landscape", "wrong_year", Some(2027))]);
        assert!(import(&mut db, &request).is_err());
        assert_eq!(count(&db, "SELECT count(*) FROM cms_dataset", []).unwrap(), 0);
        // A file name without a year still has the year in its rows.
        let csv = dir.path().join("plans.csv");
        std::fs::write(&csv, landscape_csv()).unwrap();
        let plain = Request {
            year: 2026,
            landscape: Input { path: csv, last_modified: None },
            pbp: None,
            origin: Origin::File,
            states: None,
        };
        let p = read(&plain).preview;
        assert_eq!((p.year_found, p.refused[0].reason), (Some(2027), "wrong_year"));
    }

    #[test]
    fn a_pbp_folder_whose_names_give_no_year_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("pbp");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, body) in pbp_files().iter().filter(|(n, _)| !n.contains("dictionary")) {
            std::fs::write(folder.join(name), body).unwrap();
        }
        let mut request = zips(dir.path(), &landscape_csv(), None);
        request.pbp = Some(Input { path: folder, last_modified: None });
        let p = read(&request).preview;
        assert!(!p.ready);
        let reasons: Vec<_> = p.refused.iter().map(|r| (r.file, r.reason)).collect();
        assert_eq!(reasons, [("pbp", "year_unknown")]);
    }

    #[test]
    fn a_pbp_row_with_the_wrong_column_count_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = pbp_files();
        let section_d = files.iter_mut().find(|(n, _)| n == "pbp_Section_D.txt").unwrap();
        section_d.1.extend(b"H0001\t001\t0\tstray\r\n");
        let p = read(&zips(dir.path(), &landscape_csv(), Some(&files))).preview;
        assert!(p.ready, "{p:?}");
        assert!(
            p.left_out.contains(&LeftOut { file: "pbp", reason: "column_count", count: 1 }),
            "{:?}",
            p.left_out
        );
    }

    #[test]
    fn a_zip_that_is_not_from_cms_names_the_file_it_expected() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("other.zip");
        zip_of(&other, &[("notes.txt", b"x")]);
        let request = Request {
            year: 2027,
            landscape: Input { path: other.clone(), last_modified: None },
            pbp: Some(Input { path: other, last_modified: None }),
            origin: Origin::File,
            states: None,
        };
        let p = read(&request).preview;
        let expected: Vec<_> = p.refused.iter().map(|r| (r.file, r.expected)).collect();
        assert_eq!(expected, [("landscape", Some("landscape_csv")), ("pbp", Some("pbp_Section_A.txt"))]);
        let request = zips(dir.path(), "Contract ID,Plan Name\nH0001,A\n", None);
        let p = read(&request).preview;
        assert_eq!(p.refused[0].reason, "missing_columns");
        assert!(p.refused[0].columns.contains(&"County Name".to_owned()));
    }

    #[test]
    fn an_unsafe_zip_is_refused_and_nothing_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let land = dir.path().join("CY2027_Landscape_202611.zip");
        zip_of(
            &land,
            &[("CY2027_Landscape_202611.csv", landscape_csv().as_bytes()), ("../escape.csv", b"x")],
        );
        let request = Request {
            year: 2027,
            landscape: Input { path: land, last_modified: None },
            pbp: None,
            origin: Origin::File,
            states: None,
        };
        let p = read(&request).preview;
        assert_eq!((p.refused[0].reason, p.plans), ("unsafe_path", 0));
    }

    #[test]
    fn a_failure_partway_keeps_the_earlier_dataset_complete() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = memory();
        let request = zips(dir.path(), &landscape_csv(), Some(&pbp_files()));
        import(&mut db, &request).unwrap();
        let before = count(&db, "SELECT count(*) FROM cms_figure", []).unwrap();
        db.execute_batch(
            "CREATE TEMP TRIGGER stop BEFORE INSERT ON cms_figure WHEN NEW.contract = 'H0002'
             BEGIN SELECT RAISE(ABORT, 'x'); END;",
        )
        .unwrap();
        assert!(import(&mut db, &zips(dir.path(), &landscape_csv(), None)).is_err());
        assert_eq!(count(&db, "SELECT count(*) FROM cms_figure", []).unwrap(), before);
        assert!(matching::dataset(&db, 2027, today()).unwrap().unwrap().pbp);
    }

    #[test]
    fn the_old_csv_import_still_replaces_a_cms_files_dataset() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = memory();
        import(&mut db, &zips(dir.path(), &landscape_csv(), Some(&pbp_files()))).unwrap();
        db.execute("DELETE FROM cms_dataset WHERE plan_year = 2027", []).unwrap();
        for table in ["cms_plan", "cms_area", "cms_plan_detail", "cms_figure"] {
            assert_eq!(count(&db, &format!("SELECT count(*) FROM {table}"), []).unwrap(), 0, "{table}");
        }
    }
}
