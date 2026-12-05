//! Documents, their versions, folders and links. Content lives in `vault::store`.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Mutex, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, ipc::Response};
use tauri_plugin_dialog::{DialogExt, FilePath};

use super::{Batch, Receipt, Row, count, ids, like, live, one_of, only, rows, text};
use crate::{
    app::{App, Shared, blocking, read, write},
    error::{AppError, Reason, Result, invalid},
    row,
    vault::{
        attempts::now,
        store::{self, Clash, Export, Staged, Store, Waiting, numbered},
    },
};

const KINDS: &[&str] = &["customer", "plan", "policy", "event", "task", "activity"];
const PREVIEW_TEXT: u64 = 2_000_000;
const PREVIEW_OTHER: u64 = 100_000_000;

// Records

fn validate(db: &Connection, patch: &mut Row) -> Result<()> {
    only(patch, &["name", "category", "description", "folder_id"])?;
    text(patch, "name", 200, true)?;
    text(patch, "category", 60, true)?;
    text(patch, "description", 5_000, false)?;
    text(patch, "folder_id", 64, false)?;
    if let Some(Value::String(folder)) = patch.get("folder_id") {
        live(db, "folder", folder)?;
    }
    // "medical" and "Medical" are one category.
    if let Some(Value::String(category)) = patch.get("category") {
        let known: Option<String> = db
            .query_row(
                "SELECT category FROM document WHERE category = ?1 COLLATE NOCASE AND deleted_at IS NULL LIMIT 1",
                [category],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(known) = known {
            patch.insert("category".into(), known.into());
        }
    }
    Ok(())
}

#[derive(Deserialize, Clone)]
pub struct Link {
    kind: String,
    id: String,
}

/// One staged file and what the user chose for it.
#[derive(Deserialize)]
pub struct NewFile {
    token: String,
    patch: Row,
    /// The user saw that the content exists already and wants both.
    keep: bool,
}

/// The live document that already holds this content.
fn same_content(db: &Connection, sha256: &str) -> Result<Option<(String, String)>> {
    Ok(db
        .query_row(
            "SELECT d.id, d.name FROM document_version v JOIN document d ON d.id = v.document_id
             WHERE v.sha256 = ?1 AND d.deleted_at IS NULL ORDER BY d.created_at, d.id LIMIT 1",
            [sha256],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn add_version(batch: &Batch, document: &str, staged: &Staged, name: &str) -> Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    batch.tx.execute(
        "INSERT INTO document_version (id, document_id, file, wrapped_key, size, sha256, mime, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            document,
            staged.file,
            staged.wrapped,
            staged.size as i64,
            staged.sha256,
            mime(&staged.head, name),
            now() as i64
        ],
    )?;
    Ok(id)
}

fn add_link(batch: &Batch, document: &str, link: &Link) -> Result<()> {
    if !KINDS.contains(&link.kind.as_str()) {
        return invalid("kind", Reason::NotAllowed);
    }
    live(&batch.tx, &link.kind, &link.id)?;
    let exists = count(
        &batch.tx,
        "SELECT count(*) FROM document_link WHERE document_id = ?1 AND kind = ?2 AND record_id = ?3 AND deleted_at IS NULL",
        [document, &link.kind, &link.id],
    )?;
    if exists == 0 {
        batch.create(
            "document_link",
            row! { "document_id" => document, "kind" => link.kind, "record_id" => link.id },
        )?;
    }
    Ok(())
}

/// Adds staged files as one action.
fn add(
    db: &mut Connection,
    store: &Store,
    files: Vec<(&Staged, Row, bool)>,
    links: &[Link],
) -> Result<Receipt> {
    let label = match &files[..] {
        [] => return invalid("file", Reason::Required),
        [(_, patch, _)] => format!("Add {}", patch.get("name").and_then(Value::as_str).unwrap_or("document")),
        many => format!("Add {} documents", many.len()),
    };
    let batch = Batch::begin(db, &label)?;
    let first = add_in(&batch, store, files, links)?;
    batch.commit(first)
}

/// Adds staged files inside a larger action and returns the first ID. Commit right after.
pub fn add_in(
    batch: &Batch,
    store: &Store,
    files: Vec<(&Staged, Row, bool)>,
    links: &[Link],
) -> Result<Option<String>> {
    let mut first = None;
    let mut staged = vec![];
    for (file, mut patch, keep) in files {
        patch.entry("name").or_insert(Value::Null);
        patch.entry("category").or_insert("general".into());
        validate(&batch.tx, &mut patch)?;
        if !keep && same_content(&batch.tx, &file.sha256)?.is_some() {
            return Err(AppError::Conflict);
        }
        let name = patch["name"].as_str().unwrap_or_default().to_owned();
        let id = uuid::Uuid::new_v4().to_string();
        patch.insert("id".into(), id.clone().into());
        patch.insert("current_version_id".into(), Value::Null);
        batch.create("document", patch)?;
        let version = add_version(batch, &id, file, &name)?;
        batch.update("document", &id, &row! { "current_version_id" => version }, None)?;
        for link in links {
            add_link(batch, &id, link)?;
        }
        first.get_or_insert(id);
        staged.push(file);
    }
    store.publish(&staged)?;
    Ok(first)
}

/// Makes a staged file the current version. Earlier versions stay.
fn replace(
    db: &mut Connection,
    store: &Store,
    id: &str,
    staged: &Staged,
    name: &str,
    expected: Option<i64>,
) -> Result<Receipt> {
    let batch = Batch::begin(db, "Add document version")?;
    let has_it = count(
        &batch.tx,
        "SELECT count(*) FROM document_version WHERE document_id = ?1 AND sha256 = ?2",
        [id, &staged.sha256],
    )?;
    if has_it > 0 {
        return Err(AppError::Conflict);
    }
    live(&batch.tx, "document", id)?;
    let version = add_version(&batch, id, staged, name)?;
    batch.update("document", id, &row! { "current_version_id" => version }, expected)?;
    store.publish(&[staged])?;
    batch.commit(Some(id.to_owned()))
}

fn use_version(db: &mut Connection, id: &str, version: &str, expected: Option<i64>) -> Result<Receipt> {
    let batch = Batch::begin(db, "Change current version")?;
    let owned = count(
        &batch.tx,
        "SELECT count(*) FROM document_version WHERE id = ?1 AND document_id = ?2",
        [version, id],
    )?;
    if owned == 0 {
        return Err(AppError::NotFound);
    }
    batch.update("document", id, &row! { "current_version_id" => version }, expected)?;
    batch.commit(Some(id.to_owned()))
}

fn save(db: &mut Connection, id: &str, mut patch: Row, expected: Option<i64>) -> Result<Receipt> {
    let before = live(db, "document", id)?;
    patch.retain(|k, v| before.get(k) != Some(v));
    validate(db, &mut patch)?;
    let batch = Batch::begin(db, "Edit document")?;
    batch.update("document", id, &patch, expected)?;
    batch.commit(Some(id.to_owned()))
}

/// Changes exactly these documents, or none of them.
fn bulk(db: &mut Connection, ids: Vec<String>, mut patch: Row) -> Result<Receipt> {
    let ids = exact(ids)?;
    only(&patch, &["category", "folder_id"])?;
    validate(db, &mut patch)?;
    let what = if patch.contains_key("folder_id") { "Move" } else { "Categorize" };
    let batch = Batch::begin(db, &format!("{what} documents"))?;
    for id in &ids {
        batch.update("document", id, &patch, None)?;
    }
    batch.commit(None)
}

fn exact(ids: Vec<String>) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let ids: Vec<String> = ids.into_iter().filter(|id| seen.insert(id.clone())).collect();
    if ids.is_empty() { invalid("document", Reason::Required) } else { Ok(ids) }
}

fn trash(batch: &Batch, id: &str) -> Result<()> {
    live(&batch.tx, "document", id)?;
    batch.trash_where("document_link", "document_id", id)?;
    batch.trash("document", id)
}

fn delete(db: &mut Connection, ids: Vec<String>) -> Result<Receipt> {
    let ids = exact(ids)?;
    let label = match &ids[..] {
        [id] => format!("Delete {}", live(db, "document", id)?["name"].as_str().unwrap_or("document")),
        many => format!("Delete {} documents", many.len()),
    };
    let batch = Batch::begin(db, &label)?;
    for id in &ids {
        trash(&batch, id)?;
    }
    batch.commit(None)
}

/// Every live document, with links whose record is still there. A document in a trashed folder is unfoldered.
fn list(db: &Connection, only_id: Option<&str>) -> Result<Vec<Row>> {
    let mut found = rows(
        db,
        "SELECT d.id, d.name, d.category, d.description, f.id AS folder_id, d.current_version_id, d.version, d.created_at,
            v.size, v.mime, v.added_at, (SELECT count(*) FROM document_version o WHERE o.document_id = d.id) AS versions,
            CASE WHEN b.state = 'fetch' THEN 'cloud' ELSE 'here' END AS local
         FROM document d LEFT JOIN folder f ON f.id = d.folder_id AND f.deleted_at IS NULL
         LEFT JOIN document_version v ON v.id = d.current_version_id
         LEFT JOIN sync_blob b ON b.file = v.file
         WHERE d.deleted_at IS NULL AND (?1 IS NULL OR d.id = ?1) ORDER BY d.name COLLATE NOCASE, d.created_at, d.id",
        [only_id],
    )?;
    let mut links: HashMap<String, Vec<Value>> = HashMap::new();
    let sql = format!(
        "SELECT l.id, l.document_id, l.kind, l.record_id, t.title FROM document_link l
         JOIN ({TARGETS}) t ON t.kind = l.kind AND t.id = l.record_id
         WHERE l.deleted_at IS NULL AND (?1 IS NULL OR l.document_id = ?1) ORDER BY t.title COLLATE NOCASE"
    );
    for mut link in rows(db, &sql, [only_id])? {
        if let Some(Value::String(document)) = link.remove("document_id") {
            links.entry(document).or_default().push(Value::Object(link));
        }
    }
    for row in &mut found {
        let mine = links.remove(row["id"].as_str().unwrap_or_default()).unwrap_or_default();
        row.insert("links".into(), Value::Array(mine));
    }
    Ok(found)
}

/// Every record a document can be linked to, with the words that name it.
const TARGETS: &str = "SELECT 'customer' AS kind, id, name AS title, coalesce(email, phone, '') AS detail FROM customer WHERE deleted_at IS NULL
    UNION ALL SELECT 'plan', id, name, carrier FROM plan WHERE deleted_at IS NULL
    UNION ALL SELECT 'policy', p.id, p.plan_name || ', ' || c.name, coalesce(p.policy_number, p.carrier)
        FROM policy p JOIN customer c ON c.id = p.customer_id WHERE p.deleted_at IS NULL
    UNION ALL SELECT 'event', id, name, date FROM event WHERE deleted_at IS NULL
    UNION ALL SELECT 'task', id, title, due_date FROM task WHERE deleted_at IS NULL
    UNION ALL SELECT 'activity', a.id, y.name || coalesce(', ' || c.name, ''), a.date
        FROM activity a JOIN activity_type y ON y.id = a.type_id LEFT JOIN customer c ON c.id = a.customer_id
        WHERE a.deleted_at IS NULL";

fn targets(db: &Connection, needle: &str) -> Result<Vec<Row>> {
    if needle.trim().is_empty() || needle.chars().count() > 200 {
        return Ok(vec![]);
    }
    let sql = format!(
        r"SELECT kind, id, title, detail FROM ({TARGETS}) WHERE title LIKE ?1 ESCAPE '\' OR detail LIKE ?1 ESCAPE '\'
          ORDER BY title COLLATE NOCASE, detail DESC LIMIT 30"
    );
    rows(db, &sql, [like(needle)])
}

#[derive(Serialize)]
pub struct Document {
    record: Row,
    versions: Vec<Row>,
}

fn get(db: &Connection, id: &str) -> Result<Document> {
    Ok(Document {
        record: list(db, Some(id))?.pop().ok_or(AppError::NotFound)?,
        versions: rows(
            db,
            "SELECT v.id, v.size, v.mime, v.added_at, CASE WHEN b.state = 'fetch' THEN 'cloud' ELSE 'here' END AS local
             FROM document_version v LEFT JOIN sync_blob b ON b.file = v.file
             WHERE v.document_id = ?1 ORDER BY v.added_at DESC, v.rowid DESC",
            [id],
        )?,
    })
}

fn unlink(db: &mut Connection, link: &str) -> Result<Receipt> {
    let batch = Batch::begin(db, "Remove document link")?;
    live(&batch.tx, "document_link", link)?;
    batch.trash("document_link", link)?;
    batch.commit(None)
}

fn link(db: &mut Connection, ids: Vec<String>, to: &Link) -> Result<Receipt> {
    let ids = exact(ids)?;
    let batch = Batch::begin(db, "Link document")?;
    for id in &ids {
        live(&batch.tx, "document", id)?;
        add_link(&batch, id, to)?;
    }
    batch.commit(None)
}

// Folders

pub(crate) fn save_folder(
    db: &mut Connection,
    id: Option<String>,
    mut patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    only(&patch, &["name", "parent_id"])?;
    text(&mut patch, "name", 100, true)?;
    text(&mut patch, "parent_id", 64, false)?;
    let batch = Batch::begin(db, if id.is_some() { "Edit folder" } else { "Add folder" })?;
    let before = match &id {
        Some(id) => live(&batch.tx, "folder", id)?,
        None => {
            patch.entry("name").or_insert(Value::Null);
            text(&mut patch, "name", 100, true)?;
            patch.entry("parent_id").or_insert(Value::Null);
            Row::new()
        }
    };
    let merged =
        |field: &str| patch.get(field).or(before.get(field)).and_then(Value::as_str).map(str::to_owned);
    let parent = merged("parent_id");
    // A folder can't go inside itself. The walk stops at a folder it has seen, so a loop already in the
    // tree can't hold it forever.
    let mut up = parent.clone();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(folder) = up {
        if Some(&folder) == id.as_ref() || !seen.insert(folder.clone()) {
            return invalid("parent_id", Reason::NotAllowed);
        }
        up = live(&batch.tx, "folder", &folder)?["parent_id"].as_str().map(str::to_owned);
    }
    let twins = count(
        &batch.tx,
        "SELECT count(*) FROM folder WHERE name = ?1 COLLATE NOCASE AND parent_id IS ?2 AND id IS NOT ?3 AND deleted_at IS NULL",
        params![merged("name"), parent, id],
    )?;
    if twins > 0 {
        return Err(AppError::Conflict);
    }
    let id = match id {
        Some(id) => {
            batch.update("folder", &id, &patch, expected)?;
            id
        }
        None => batch.create("folder", patch)?,
    };
    batch.commit(Some(id))
}

/// The folder and everything below it.
fn tree(db: &Connection, id: &str) -> Result<Vec<String>> {
    live(db, "folder", id)?;
    let mut all = vec![id.to_owned()];
    let mut next = 0;
    while next < all.len() {
        for child in ids(db, "folder", "parent_id", &all[next])? {
            if !all.contains(&child) {
                all.push(child);
            }
        }
        next += 1;
    }
    Ok(all)
}

fn preview_folder(db: &Connection, id: &str) -> Result<Value> {
    let folders = tree(db, id)?;
    let mut documents = 0;
    for folder in &folders {
        documents += ids(db, "document", "folder_id", folder)?.len();
    }
    Ok(json!({
        "inside": ids(db, "document", "folder_id", id)?.len() + ids(db, "folder", "parent_id", id)?.len(),
        "folders": folders.len() - 1,
        "documents": documents,
    }))
}

/// Removes a folder. What is inside moves up one level, or goes to Trash with it.
pub(crate) fn delete_folder(db: &mut Connection, id: &str, contents: &str) -> Result<Receipt> {
    one_of(&row! { "contents" => contents }, "contents", &["up", "trash"])?;
    let folder = live(db, "folder", id)?;
    let batch = Batch::begin(db, &format!("Delete folder {}", folder["name"].as_str().unwrap_or_default()))?;
    if contents == "trash" {
        for folder in tree(&batch.tx, id)? {
            for document in ids(&batch.tx, "document", "folder_id", &folder)? {
                trash(&batch, &document)?;
            }
            batch.trash("folder", &folder)?;
        }
    } else {
        for document in ids(&batch.tx, "document", "folder_id", id)? {
            batch.update("document", &document, &row! { "folder_id" => folder["parent_id"] }, None)?;
        }
        for child in ids(&batch.tx, "folder", "parent_id", id)? {
            batch.update("folder", &child, &row! { "parent_id" => folder["parent_id"] }, None)?;
        }
        batch.trash("folder", id)?;
    }
    batch.commit(None)
}

/// Live folders. One whose parent is in Trash shows at the top level.
const FOLDERS: &str = "SELECT f.id, f.name, p.id AS parent_id, f.version,
        (SELECT count(*) FROM document d WHERE d.folder_id = f.id AND d.deleted_at IS NULL) AS documents
    FROM folder f LEFT JOIN folder p ON p.id = f.parent_id AND p.deleted_at IS NULL
    WHERE f.deleted_at IS NULL ORDER BY f.name COLLATE NOCASE";

// Content

/// The type, from the content first. A wrong extension can't make the app treat a file as something else.
pub fn mime(head: &[u8], name: &str) -> &'static str {
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let looks_like_text = !head.contains(&0) && utf8_start(head);
    // Some PDFs start with other bytes. Plain text that only mentions the marker is not a PDF.
    if at(0, b"%PDF-") || (!looks_like_text && head.windows(5).any(|w| w == b"%PDF-")) {
        return "application/pdf";
    }
    if at(0, b"\x89PNG\r\n\x1a\n") {
        return "image/png";
    }
    if at(0, b"\xff\xd8\xff") {
        return "image/jpeg";
    }
    if at(0, b"GIF87a") || at(0, b"GIF89a") {
        return "image/gif";
    }
    if at(0, b"RIFF") && at(8, b"WEBP") {
        return "image/webp";
    }
    if at(4, b"ftyp") && [&b"heic"[..], b"heix", b"mif1", b"msf1"].iter().any(|brand| at(8, brand)) {
        return "image/heic";
    }
    if at(0, b"II*\0") || at(0, b"MM\0*") {
        return "image/tiff";
    }
    if !looks_like_text {
        return match extension.as_str() {
            "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            _ => "application/octet-stream",
        };
    }
    match extension.as_str() {
        "md" | "markdown" => "text/markdown",
        "json" => "application/json",
        "csv" => "text/csv",
        _ => "text/plain",
    }
}

/// True for UTF-8 that may be cut off in the middle of its last character.
fn utf8_start(head: &[u8]) -> bool {
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(error) => error.error_len().is_none(),
    }
}

/// False means the app has no preview for this type or size.
fn can_preview(mime: &str, size: u64) -> bool {
    match mime {
        "text/plain" | "text/csv" | "text/markdown" | "application/json" => size <= PREVIEW_TEXT,
        "application/pdf" => size <= PREVIEW_OTHER,
        _ => mime.starts_with("image/") && size <= PREVIEW_OTHER,
    }
}

struct Content {
    name: String,
    file: String,
    wrapped: Vec<u8>,
    size: u64,
    mime: String,
}

/// Where a version's bytes are. Only for a document that isn't in Trash.
fn content(db: &Connection, version: &str) -> Result<Content> {
    db.query_row(
        "SELECT d.name, v.file, v.wrapped_key, v.size, v.mime FROM document_version v
         JOIN document d ON d.id = v.document_id WHERE v.id = ?1 AND d.deleted_at IS NULL",
        [version],
        |r| {
            Ok(Content {
                name: r.get(0)?,
                file: r.get(1)?,
                wrapped: r.get(2)?,
                size: r.get::<_, i64>(3)? as u64,
                mime: r.get(4)?,
            })
        },
    )
    .optional()?
    .ok_or(AppError::NotFound)
}

/// A name that is safe in any folder.
fn file_name(name: &str, mime: &str) -> String {
    let clean: String =
        name.chars().map(|c| if c.is_control() || matches!(c, '/' | ':' | '\\') { '_' } else { c }).collect();
    let mut clean = clean.trim().trim_start_matches('.').to_owned();
    // Cut the middle, not the extension.
    let extension = clean.rsplit_once('.').map(|(_, e)| e.to_owned()).filter(|e| (1..=10).contains(&e.len()));
    if clean.len() > 200 {
        let mut end = 190;
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean.truncate(end);
        if let Some(extension) = &extension {
            clean = format!("{clean}.{extension}");
        }
    }
    if clean.is_empty() {
        clean = "Document".into();
    }
    if extension.is_none() {
        let known = match mime {
            "application/pdf" => "pdf",
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            "image/heic" => "heic",
            "image/tiff" => "tiff",
            "text/markdown" => "md",
            "application/json" => "json",
            "text/csv" => "csv",
            "text/plain" => "txt",
            _ => return clean,
        };
        clean = format!("{clean}.{known}");
    }
    clean
}

/// A different name for each file in one export, compared the way macOS does.
fn distinct(names: Vec<String>) -> Vec<String> {
    let mut taken = HashSet::new();
    names
        .into_iter()
        .map(|name| {
            (1..).map(|n| numbered(&name, n)).find(|n| taken.insert(n.to_lowercase())).unwrap_or(name)
        })
        .collect()
}

// Files the user chose. The page only ever sees a token and a name, never a path.

#[derive(Serialize)]
pub struct Picked {
    token: String,
    name: String,
}

/// Paths from the last drop. The page can't add to this.
static DROPPED: Mutex<Option<(Instant, Vec<PathBuf>)>> = Mutex::new(None);

/// Keeps the paths of a drop, or forgets them.
pub fn dropped(paths: Option<Vec<PathBuf>>) {
    *DROPPED.lock().unwrap_or_else(|e| e.into_inner()) = paths.map(|p| (Instant::now(), p));
}

fn take_dropped() -> Vec<PathBuf> {
    let taken = DROPPED.lock().unwrap_or_else(|e| e.into_inner()).take();
    // A page that ignored a drop must not make it appear later.
    taken.filter(|(at, _)| at.elapsed() < Duration::from_secs(10)).map(|(_, paths)| paths).unwrap_or_default()
}

fn alive(shared: &Shared, epoch: u64) -> impl Fn() -> bool {
    move || shared.epoch.load(Ordering::SeqCst) == epoch
}

/// Puts files on the desk of the vault that was open when the user asked.
fn receive(shared: &Shared, epoch: u64, paths: Vec<PathBuf>) -> Result<Vec<Picked>> {
    let mut vault = shared.vault();
    let (_, _, desk) = vault.workspace()?;
    if !alive(shared, epoch)() {
        return Err(AppError::Locked);
    }
    Ok(paths
        .into_iter()
        .map(|path| {
            let token = uuid::Uuid::new_v4().to_string();
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            desk.waiting.insert(token.clone(), Waiting { name: name.clone(), path, staged: None });
            Picked { token, name }
        })
        .collect())
}

enum Choose {
    File,
    Files,
    // iOS has no folder panel. Its export goes to the share sheet (records/handoff.rs).
    #[cfg(desktop)]
    Folder,
}

/// Opens the system panel. Empty when the user cancels.
fn choose(app: &AppHandle, what: Choose) -> Result<Vec<PathBuf>> {
    let (send, receive) = mpsc::channel::<Vec<FilePath>>();
    let panel = app.dialog().file();
    match what {
        Choose::File => panel.pick_file(move |p| drop(send.send(p.into_iter().collect()))),
        Choose::Files => panel.pick_files(move |p| drop(send.send(p.unwrap_or_default()))),
        #[cfg(desktop)]
        Choose::Folder => panel.pick_folder(move |p| drop(send.send(p.into_iter().collect()))),
    }
    let chosen = receive.recv().unwrap_or_default();
    chosen.into_iter().map(|p| p.into_path().map_err(|_| AppError::Storage)).collect()
}

/// Tells pages about a drag over the window. They learn that something happened, not which files.
pub fn on_drag(window: &tauri::Window, event: &tauri::DragDropEvent) {
    use tauri::DragDropEvent::{Drop, Enter, Leave};
    let state = match event {
        Enter { .. } => "over",
        Drop { paths, .. } => take_drop(&window.state::<std::sync::Arc<Shared>>(), paths.clone()),
        Leave => "leave",
        _ => return,
    };
    if let Some(webview) = window.get_webview_window(window.label()) {
        tell_drag(&webview, state);
    }
}

/// Keeps the paths of a drop while the vault is open. Returns what the page should hear.
/// iOS calls this for files dropped on the iPad (swift/ios/Drop.swift).
pub fn take_drop(shared: &Shared, paths: Vec<PathBuf>) -> &'static str {
    // Never wait here: this is the main thread.
    let open = shared.vault.try_lock().is_ok_and(|v| v.require_open().is_ok());
    dropped(open.then_some(paths));
    if open { "drop" } else { "leave" }
}

/// `state` is "over", "drop" or "leave".
pub fn tell_drag(webview: &tauri::WebviewWindow, state: &'static str) {
    let _ =
        webview.eval(format!("window.dispatchEvent(new CustomEvent('files-drag', {{ detail: '{state}' }}))"));
}

#[derive(Serialize)]
pub struct Prepared {
    state: &'static str,
    size: Option<u64>,
    /// A document, or another file in this list when `id` is null, with the same content.
    same: Option<Value>,
}

/// Encrypts one chosen file. Nothing is listed until `document_add`.
fn prepare(shared: &Shared, epoch: u64, token: &str) -> Result<Prepared> {
    let (path, store) = {
        let mut vault = shared.vault();
        let (_, store, desk) = vault.workspace()?;
        (desk.waiting.get(token).ok_or(AppError::NotFound)?.path.clone(), store.clone())
    };
    let refused = |state| Ok(Prepared { state, size: None, same: None });
    let staged = match store.stage(&path, &alive(shared, epoch)) {
        Ok(staged) => staged,
        Err(AppError::Invalid { reason: Reason::TooLong, .. }) => return refused("too_large"),
        Err(AppError::Invalid { .. }) => return refused("unreadable"),
        Err(AppError::Locked) => return Err(AppError::Locked),
        Err(_) => return refused("failed"),
    };
    let mut vault = shared.vault();
    let (db, _, desk) = vault.workspace()?;
    if !alive(shared, epoch)() {
        return Err(AppError::Locked);
    }
    let same = match same_content(db, &staged.sha256)? {
        Some((id, name)) => Some(json!({ "id": id, "name": name })),
        None => desk
            .waiting
            .iter()
            .find(|(other, w)| {
                *other != token && w.staged.as_ref().is_some_and(|s| s.sha256 == staged.sha256)
            })
            .map(|(_, w)| json!({ "id": null, "name": w.name })),
    };
    let size = Some(staged.size);
    // Removed from the list while it was being read.
    desk.waiting.get_mut(token).ok_or(AppError::NotFound)?.staged = Some(staged);
    Ok(Prepared { state: "ready", size, same })
}

fn add_prepared(shared: &Shared, epoch: u64, files: Vec<NewFile>, links: &[Link]) -> Result<Receipt> {
    let mut vault = shared.vault();
    let (db, store, desk) = vault.workspace()?;
    if !alive(shared, epoch)() {
        return Err(AppError::Locked);
    }
    let tokens: Vec<String> = files.iter().map(|f| f.token.clone()).collect();
    if tokens.iter().collect::<HashSet<_>>().len() != tokens.len() {
        return Err(AppError::Conflict);
    }
    let staged = files
        .into_iter()
        .map(|f| {
            let staged =
                desk.waiting.get(&f.token).and_then(|w| w.staged.as_ref()).ok_or(AppError::NotFound)?;
            Ok((staged, f.patch, f.keep))
        })
        .collect::<Result<Vec<_>>>()?;
    let receipt = add(db, store, staged, links)?;
    for token in &tokens {
        desk.waiting.remove(token);
    }
    Ok(receipt)
}

#[derive(Serialize)]
pub struct ExportPlan {
    token: String,
    folder: String,
    files: usize,
    /// Names that are already in the folder.
    clashes: Vec<String>,
}

fn plan_export(shared: &Shared, epoch: u64, versions: Vec<String>, folder: PathBuf) -> Result<ExportPlan> {
    let mut vault = shared.vault();
    let (db, _, desk) = vault.workspace()?;
    if !alive(shared, epoch)() {
        return Err(AppError::Locked);
    }
    let clashes = export_names(db, &versions)?
        .into_iter()
        .filter(|name| std::fs::symlink_metadata(folder.join(name)).is_ok())
        .collect();
    let plan = ExportPlan {
        token: uuid::Uuid::new_v4().to_string(),
        folder: folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        files: versions.len(),
        clashes,
    };
    desk.exports.clear();
    desk.exports.insert(plan.token.clone(), Export { folder, versions });
    Ok(plan)
}

fn export_names(db: &Connection, versions: &[String]) -> Result<Vec<String>> {
    let names = versions
        .iter()
        .map(|v| content(db, v).map(|c| file_name(&c.name, &c.mime)))
        .collect::<Result<Vec<_>>>()?;
    Ok(distinct(names))
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Exported {
    done: usize,
    /// Names that could not be written, with the reason.
    failed: Vec<(String, AppError)>,
}

fn run_export(shared: &Shared, epoch: u64, token: &str, clash: Clash) -> Result<Exported> {
    let (export, names, store) = {
        let mut vault = shared.vault();
        let (db, store, desk) = vault.workspace()?;
        // One confirmation allows one export.
        let export = desk.exports.remove(token).ok_or(AppError::NotFound)?;
        let names = export_names(db, &export.versions)?;
        (export, names, store.clone())
    };
    let mut report = Exported { done: 0, failed: vec![] };
    for (version, name) in export.versions.iter().zip(names) {
        let begin = |path: &Path| store::note_export(shared.vault().require_open()?, path);
        let end = |path: &Path| store::forget_export(shared.vault().require_open()?, path);
        let found = content(shared.vault().require_open()?, version);
        let written = found.and_then(|c| {
            let version = (c.file.as_str(), c.wrapped.as_slice(), c.size);
            let written =
                store.export(version, &export.folder, &name, clash, &alive(shared, epoch), begin, end);
            not_downloaded(shared, &store, &c.file, written)
        });
        match written {
            Ok(_) => report.done += 1,
            Err(AppError::Locked) => return Err(AppError::Locked),
            Err(error) => report.failed.push((name, error)),
        }
    }
    Ok(report)
}

/// The current version of each document, in order.
fn current_versions(db: &Connection, ids: Vec<String>) -> Result<Vec<String>> {
    exact(ids)?
        .iter()
        .map(|id| {
            let version = live(db, "document", id)?["current_version_id"].as_str().map(str::to_owned);
            version.ok_or(AppError::NotFound)
        })
        .collect()
}

#[tauri::command]
pub async fn document_list(shared: App<'_>) -> Result<Vec<Row>> {
    read(&shared, |db| list(db, None)).await
}

#[tauri::command]
pub async fn document_get(shared: App<'_>, id: String) -> Result<Document> {
    read(&shared, move |db| get(db, &id)).await
}

#[tauri::command]
pub async fn document_save(
    shared: App<'_>,
    id: String,
    patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| save(db, &id, patch, expected)).await
}

#[tauri::command]
pub async fn document_bulk(shared: App<'_>, ids: Vec<String>, patch: Row) -> Result<Receipt> {
    write(&shared, move |db| bulk(db, ids, patch)).await
}

#[tauri::command]
pub async fn document_delete(shared: App<'_>, ids: Vec<String>) -> Result<Receipt> {
    write(&shared, move |db| delete(db, ids)).await
}

#[tauri::command]
pub async fn document_link(shared: App<'_>, ids: Vec<String>, to: Link) -> Result<Receipt> {
    write(&shared, move |db| link(db, ids, &to)).await
}

#[tauri::command]
pub async fn document_unlink(shared: App<'_>, link: String) -> Result<Receipt> {
    write(&shared, move |db| unlink(db, &link)).await
}

#[tauri::command]
pub async fn document_targets(shared: App<'_>, text: String) -> Result<Vec<Row>> {
    read(&shared, move |db| targets(db, &text)).await
}

#[tauri::command]
pub async fn document_use_version(
    shared: App<'_>,
    id: String,
    version: String,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| use_version(db, &id, &version, expected)).await
}

#[tauri::command]
pub async fn document_pick(app: AppHandle, shared: App<'_>, many: bool) -> Result<Vec<Picked>> {
    blocking(&shared, move |s, epoch| {
        s.vault().require_open()?;
        let paths = choose(&app, if many { Choose::Files } else { Choose::File })?;
        receive(s, epoch, paths)
    })
    .await
}

/// What the document camera gave. Matches swift/ios/ScanDevices.swift.
#[cfg(target_os = "ios")]
fn camera_document(path: &std::path::Path) -> Result<Vec<PathBuf>> {
    use std::ffi::{CString, c_char};
    // SAFETY: this matches `ns_camera_document` in swift/ios/ScanDevices.swift. Swift copies the path.
    unsafe extern "C" {
        fn ns_camera_document(path: *const c_char) -> i32;
    }
    let text = CString::new(path.to_str().ok_or(AppError::Storage)?).map_err(|_| AppError::Storage)?;
    match unsafe { ns_camera_document(text.as_ptr()) } {
        0 => Ok(vec![]),
        -1 => Err(AppError::Invalid { field: "camera", reason: Reason::NotAllowed }),
        n if n > 0 => Ok(vec![path.to_path_buf()]),
        _ => Err(AppError::Storage),
    }
}

/// Scans paper with the document camera into one PDF and puts it on the desk, like a picked file.
/// Empty when the user cancels. iPhone and iPad only: the Mac adds scans from Continuity Camera as files.
#[tauri::command]
pub async fn document_camera(shared: App<'_>) -> Result<Vec<Picked>> {
    blocking(&shared, |s, epoch| {
        s.vault().require_open()?;
        #[cfg(target_os = "ios")]
        {
            let folder = super::handoff::incoming_folder()?;
            let name = format!("Scan {}.pdf", chrono::Local::now().format("%Y-%m-%d %H.%M"));
            // The vault stays free while the camera is open, so a lock can close it. The camera covers the
            // page and its taps don't reach it, so the idle lock waits meanwhile; backgrounding still locks.
            let paths = {
                let _work = crate::app::LongWork::begin();
                camera_document(&folder.join(name))?
            };
            receive(s, epoch, paths)
        }
        #[cfg(not(target_os = "ios"))]
        {
            let _ = epoch;
            Err(AppError::NotFound)
        }
    })
    .await
}

#[tauri::command]
pub async fn document_dropped(shared: App<'_>) -> Result<Vec<Picked>> {
    blocking(&shared, |s, epoch| {
        s.vault().require_open()?;
        receive(s, epoch, take_dropped())
    })
    .await
}

#[tauri::command]
pub async fn document_prepare(shared: App<'_>, token: String) -> Result<Prepared> {
    blocking(&shared, move |s, epoch| prepare(s, epoch, &token)).await
}

#[tauri::command]
pub async fn document_discard(shared: App<'_>, tokens: Vec<String>) -> Result<()> {
    blocking(&shared, move |s, _| {
        let mut vault = s.vault();
        let (_, _, desk) = vault.workspace()?;
        desk.waiting.retain(|token, _| !tokens.contains(token));
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn document_add(shared: App<'_>, files: Vec<NewFile>, links: Vec<Link>) -> Result<Receipt> {
    blocking(&shared, move |s, epoch| add_prepared(s, epoch, files, &links)).await
}

#[tauri::command]
pub async fn document_replace(
    shared: App<'_>,
    id: String,
    token: String,
    expected: Option<i64>,
) -> Result<Receipt> {
    blocking(&shared, move |s, epoch| {
        let mut vault = s.vault();
        let (db, store, desk) = vault.workspace()?;
        if !alive(s, epoch)() {
            return Err(AppError::Locked);
        }
        let waiting = desk.waiting.get(&token).ok_or(AppError::NotFound)?;
        let staged = waiting.staged.as_ref().ok_or(AppError::NotFound)?;
        let receipt = replace(db, store, &id, staged, &waiting.name, expected)?;
        desk.waiting.remove(&token);
        Ok(receipt)
    })
    .await
}

#[tauri::command]
pub async fn document_read(shared: App<'_>, version: String) -> Result<Response> {
    blocking(&shared, move |s, epoch| {
        let (found, store) = {
            let mut vault = s.vault();
            let (db, store, _) = vault.workspace()?;
            (content(db, &version)?, store.clone())
        };
        if !can_preview(&found.mime, found.size) {
            return invalid("file", Reason::NotAllowed);
        }
        let read = store.read(&found.file, &found.wrapped, found.size, &alive(s, epoch));
        not_downloaded(s, &store, &found.file, read).map(Response::new)
    })
    .await
}

/// The name and bytes of one version, for a scan that takes its pages from a document. A file that is
/// still in iCloud fails with `NotDownloaded`.
pub fn read_version(
    shared: &Shared,
    epoch: u64,
    version: &str,
) -> Result<(String, zeroize::Zeroizing<Vec<u8>>)> {
    let (found, store) = {
        let mut vault = shared.vault();
        let (db, store, _) = vault.workspace()?;
        (content(db, version)?, store.clone())
    };
    let read = store.read(&found.file, &found.wrapped, found.size, &alive(shared, epoch));
    let bytes = not_downloaded(shared, &store, &found.file, read)?;
    Ok((found.name, zeroize::Zeroizing::new(bytes)))
}

/// Adds one staged file as a new document, for a scan sent from an iPhone.
pub fn add_staged(db: &mut Connection, store: &Store, staged: &Staged, name: &str) -> Result<Receipt> {
    add(db, store, vec![(staged, row! { "name" => name, "category" => "general" }, true)], &[])
}

/// A file another device added that this one hasn't downloaded is not damaged: it is in iCloud.
fn not_downloaded<T>(shared: &Shared, store: &Store, file: &str, result: Result<T>) -> Result<T> {
    match result {
        Err(AppError::Damaged)
            if !store.has(file)
                && crate::sync::blobs::not_downloaded(shared.vault().require_open()?, file)? =>
        {
            Err(AppError::NotDownloaded)
        }
        other => other,
    }
}

/// Where one version's file is: on this device, in iCloud, or on its way down.
fn download_state(shared: &Shared, version: &str, want: bool) -> Result<crate::sync::blobs::Download> {
    use crate::sync::{blobs, worker};
    let mut vault = shared.vault();
    let keys = vault.current_sync_keys()?;
    let (db, store, _) = vault.workspace()?;
    let found = content(db, version)?;
    if want {
        blobs::want(db, &found.file)?;
    }
    let link = worker::link().filter(|l| l.on());
    let state = blobs::download(link.map(|l| &l.folder), db, &keys, store, &found.file, blobs::POLICY)?;
    if want && state.state != "here" {
        worker::poke();
        crate::sync::bridge::blobs();
    }
    Ok(state)
}

/// How far the download of a version's file is.
#[tauri::command]
pub async fn document_download_state(
    shared: App<'_>,
    version: String,
) -> Result<crate::sync::blobs::Download> {
    blocking(&shared, move |s, _| download_state(s, &version, false)).await
}

/// Starts downloading a version's file from iCloud. The Mac downloads every file on its own; iOS only the
/// ones the user opens.
#[tauri::command]
pub async fn document_download(shared: App<'_>, version: String) -> Result<crate::sync::blobs::Download> {
    blocking(&shared, move |s, _| download_state(s, &version, true)).await
}

/// Asks for a folder. Give either documents, for their current versions, or one version.
#[tauri::command]
pub async fn document_export_choose(
    app: AppHandle,
    shared: App<'_>,
    ids: Vec<String>,
    version: Option<String>,
) -> Result<Option<ExportPlan>> {
    blocking(&shared, move |s, epoch| {
        let versions = match version {
            Some(version) => vec![version],
            None => current_versions(s.vault().require_open()?, ids)?,
        };
        #[cfg(desktop)]
        let Some(folder) = choose(&app, Choose::Folder)?.pop() else { return Ok(None) };
        // iOS writes to an empty temporary folder, then offers the files in the share sheet.
        #[cfg(target_os = "ios")]
        let folder = {
            let _ = &app;
            super::handoff::share_folder()?
        };
        plan_export(s, epoch, versions, folder).map(Some)
    })
    .await
}

#[tauri::command]
pub async fn document_export_run(shared: App<'_>, token: String, clash: String) -> Result<Exported> {
    let clash = match clash.as_str() {
        "refuse" => Clash::Refuse,
        "rename" => Clash::Rename,
        "replace" => Clash::Replace,
        _ => return invalid("clash", Reason::NotAllowed),
    };
    blocking(&shared, move |s, epoch| export_now(s, epoch, &token, clash)).await
}

#[cfg(desktop)]
fn export_now(shared: &Shared, epoch: u64, token: &str, clash: Clash) -> Result<Exported> {
    run_export(shared, epoch, token, clash)
}

/// iOS writes the copies to a temporary folder, offers them in the share sheet, then removes them.
#[cfg(target_os = "ios")]
fn export_now(shared: &Shared, epoch: u64, token: &str, clash: Clash) -> Result<Exported> {
    use super::handoff;
    let folder = {
        let mut vault = shared.vault();
        let (_, _, desk) = vault.workspace()?;
        desk.exports.get(token).map(|e| e.folder.clone())
    };
    let report = run_export(shared, epoch, token, clash);
    let Some(folder) = folder else { return report };
    let shared_it = report.and_then(|mut report| {
        // The vault is not held here, so a lock can close the sheet.
        if report.done > 0 && !handoff::share(&handoff::files(&folder)?)? {
            // Cancelled, so no copy left the app.
            report.done = 0;
        }
        Ok(report)
    });
    let _ = std::fs::remove_dir_all(&folder);
    shared_it
}

#[tauri::command]
pub async fn folder_list(shared: App<'_>) -> Result<Vec<Row>> {
    read(&shared, |db| rows(db, FOLDERS, [])).await
}

#[tauri::command]
pub async fn folder_save(
    shared: App<'_>,
    id: Option<String>,
    patch: Row,
    expected: Option<i64>,
) -> Result<Receipt> {
    write(&shared, move |db| save_folder(db, id, patch, expected)).await
}

#[tauri::command]
pub async fn folder_delete_preview(shared: App<'_>, id: String) -> Result<Value> {
    read(&shared, move |db| preview_folder(db, &id)).await
}

#[tauri::command]
pub async fn folder_delete(shared: App<'_>, id: String, contents: String) -> Result<Receipt> {
    write(&shared, move |db| delete_folder(db, &id, &contents)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        records::{purge, restore, undo},
        vault::{Vault, crypto::Key, db::memory},
    };
    use std::{fs, sync::atomic::AtomicU64};

    struct Desk {
        dir: tempfile::TempDir,
        store: Store,
        db: Connection,
    }

    fn desk() -> Desk {
        let dir = tempfile::tempdir().unwrap();
        Desk { store: Store::new(dir.path(), Key::random()), db: memory(), dir }
    }

    impl Desk {
        fn put(&mut self, name: &str, bytes: &[u8], links: &[Link]) -> String {
            let staged = self.store.stage_from(bytes, &|| true).unwrap();
            let files = vec![(&staged, row! { "name" => name }, false)];
            add(&mut self.db, &self.store, files, links).unwrap().id.unwrap()
        }

        fn replace(&mut self, id: &str, bytes: &[u8]) -> Result<Receipt> {
            let staged = self.store.stage_from(bytes, &|| true).unwrap();
            replace(&mut self.db, &self.store, id, &staged, "x.txt", None)
        }

        fn bytes(&self, version: &str) -> Result<Vec<u8>> {
            let c = content(&self.db, version)?;
            self.store.read(&c.file, &c.wrapped, c.size, &|| true)
        }

        fn current(&self, id: &str) -> Vec<u8> {
            let version =
                live(&self.db, "document", id).unwrap()["current_version_id"].as_str().unwrap().to_owned();
            self.bytes(&version).unwrap()
        }

        fn record(&mut self, table: &str, row: Row) -> Link {
            let batch = Batch::begin(&mut self.db, "Add").unwrap();
            let id = batch.create(table, row).unwrap();
            batch.commit(None).unwrap();
            Link { kind: table.to_owned(), id }
        }

        fn folder(&mut self, name: &str, parent: Option<&str>) -> String {
            let patch = row! { "name" => name, "parent_id" => parent };
            save_folder(&mut self.db, None, patch, None).unwrap().id.unwrap()
        }

        fn files(&self) -> usize {
            fs::read_dir(self.dir.path().join("files")).map_or(0, Iterator::count)
        }

        fn names(&self) -> Vec<String> {
            list(&self.db, None).unwrap().iter().map(|r| r["name"].as_str().unwrap().to_owned()).collect()
        }
    }

    #[test]
    fn added_document_has_its_details_and_bad_input_adds_nothing() {
        let mut d = desk();
        let customer = d.record("customer", row! { "name" => "Ann" });
        let staged = d.store.stage_from(&b"hello"[..], &|| true).unwrap();
        for patch in [
            Row::new(),
            row! { "name" => " " },
            row! { "name" => "a", "folder_id" => "missing" },
            row! { "name" => "a", "deleted_at" => 1 },
            row! { "name" => "a", "category" => "x".repeat(61) },
        ] {
            assert!(add(&mut d.db, &d.store, vec![(&staged, patch, false)], &[]).is_err());
        }
        let patch = row! { "name" => "Rx list.txt", "category" => "Medical", "description" => " notes " };
        let missing = Link { kind: "customer".into(), id: "none".into() };
        assert!(add(&mut d.db, &d.store, vec![(&staged, patch.clone(), false)], &[missing]).is_err());
        assert_eq!((d.names().len(), d.files()), (0, 0));
        let id = add(&mut d.db, &d.store, vec![(&staged, patch, false)], &[customer]).unwrap().id.unwrap();
        let found = get(&d.db, &id).unwrap();
        assert_eq!(found.record["category"], "Medical");
        assert_eq!(found.record["description"], "notes");
        assert_eq!(
            (found.record["size"].as_i64(), found.record["mime"].as_str()),
            (Some(5), Some("text/plain"))
        );
        assert_eq!(found.record["links"][0]["title"], "Ann");
        assert_eq!(d.current(&id), b"hello");
        // Wrapped keys and file names stay in Rust.
        assert!(!serde_json::to_string(&found).unwrap().contains("wrapped"));
    }

    #[test]
    fn one_document_shows_under_every_kind_of_record() {
        let mut d = desk();
        let customer = d.record("customer", row! { "name" => "Ann" });
        let plan = d.record("plan", row! { "name" => "Rx", "plan_type_id" => "pt-drug", "carrier" => "C" });
        let policy =
            row! { "customer_id" => customer.id, "plan_name" => "Rx", "plan_type" => "T", "carrier" => "C" };
        let policy = d.record("policy", policy);
        let event = d.record("event", row! { "name" => "Fair", "kind" => "seminar", "date" => "2026-01-01" });
        let task = d.record("task", row! { "title" => "Call", "due_date" => "2026-01-01" });
        let activity = row! { "type_id" => "at-call", "date" => "2026-01-01", "customer_id" => customer.id };
        let activity = d.record("activity", activity);
        let id = d.put("a.txt", b"a", &[customer]);
        for to in [plan, policy, event, task, activity] {
            link(&mut d.db, vec![id.clone()], &to).unwrap();
            link(&mut d.db, vec![id.clone()], &to).unwrap();
        }
        let links = get(&d.db, &id).unwrap().record["links"].as_array().unwrap().clone();
        let mut kinds: Vec<_> = links.iter().map(|l| l["kind"].as_str().unwrap()).collect();
        kinds.sort_unstable();
        assert_eq!(kinds, ["activity", "customer", "event", "plan", "policy", "task"]);
        assert_eq!((d.names().len(), d.files()), (1, 1));
        let receipt = unlink(&mut d.db, links[0]["id"].as_str().unwrap()).unwrap();
        assert_eq!(get(&d.db, &id).unwrap().record["links"].as_array().unwrap().len(), 5);
        undo(&mut d.db, &receipt.batch).unwrap();
        assert_eq!(get(&d.db, &id).unwrap().record["links"].as_array().unwrap().len(), 6);
        let bad = Link { kind: "document".into(), id: id.clone() };
        assert!(link(&mut d.db, vec![id], &bad).is_err());
        assert_eq!(targets(&d.db, "ann").unwrap().len(), 3);
        assert!(targets(&d.db, " ").unwrap().is_empty());
        assert!(targets(&d.db, "%").unwrap().is_empty());
    }

    #[test]
    fn trashed_link_target_is_hidden_and_the_document_stays() {
        let mut d = desk();
        let plan = d.record("plan", row! { "name" => "Rx", "plan_type_id" => "pt-drug", "carrier" => "C" });
        let id = d.put("a.txt", b"a", std::slice::from_ref(&plan));
        let batch = Batch::begin(&mut d.db, "Delete").unwrap();
        batch.trash("plan", &plan.id).unwrap();
        batch.commit(None).unwrap();
        assert!(get(&d.db, &id).unwrap().record["links"].as_array().unwrap().is_empty());
    }

    #[test]
    fn same_content_needs_a_choice_and_same_name_does_not() {
        let mut d = desk();
        let first = d.put("card.txt", b"same", &[]);
        let staged = d.store.stage_from(&b"same"[..], &|| true).unwrap();
        assert_eq!(same_content(&d.db, &staged.sha256).unwrap().unwrap().0, first);
        let file = |keep| vec![(&staged, row! { "name" => "copy.txt" }, keep)];
        assert_eq!(add(&mut d.db, &d.store, file(false), &[]).err(), Some(AppError::Conflict));
        add(&mut d.db, &d.store, file(true), &[]).unwrap();
        let other = d.put("card.txt", b"different", &[]);
        assert_eq!(d.names(), ["card.txt", "card.txt", "copy.txt"]);
        assert_ne!(first, other);
        assert_eq!((d.current(&first), d.current(&other)), (b"same".to_vec(), b"different".to_vec()));
        // The same content twice in one list also needs a choice.
        let (a, b) = (
            d.store.stage_from(&b"z"[..], &|| true).unwrap(),
            d.store.stage_from(&b"z"[..], &|| true).unwrap(),
        );
        let twice = vec![(&a, row! { "name" => "a" }, false), (&b, row! { "name" => "b" }, false)];
        assert_eq!(add(&mut d.db, &d.store, twice, &[]).err(), Some(AppError::Conflict));
        assert_eq!(d.names().len(), 3);
    }

    #[test]
    fn trashed_content_is_not_a_duplicate() {
        let mut d = desk();
        let id = d.put("a", b"a", &[]);
        delete(&mut d.db, vec![id]).unwrap();
        d.put("a", b"a", &[]);
    }

    #[test]
    fn new_version_keeps_the_earlier_one_until_the_document_is_purged() {
        let mut d = desk();
        let id = d.put("a.txt", b"one", &[]);
        let receipt = d.replace(&id, b"two").unwrap();
        assert_eq!(d.current(&id), b"two");
        let versions = get(&d.db, &id).unwrap().versions;
        assert_eq!(versions.len(), 2);
        assert_eq!(d.bytes(versions[1]["id"].as_str().unwrap()).unwrap(), b"one");
        assert_eq!(d.replace(&id, b"one").err(), Some(AppError::Conflict), "it already has that content");
        undo(&mut d.db, &receipt.batch).unwrap();
        assert_eq!(d.current(&id), b"one");
        let newest = versions[0]["id"].as_str().unwrap();
        use_version(&mut d.db, &id, newest, None).unwrap();
        assert_eq!(d.current(&id), b"two");
        let other = d.put("b.txt", b"three", &[]);
        assert_eq!(use_version(&mut d.db, &other, newest, None).err(), Some(AppError::NotFound));
        let batch = delete(&mut d.db, vec![id]).unwrap().batch;
        assert_eq!(d.bytes(newest).err(), Some(AppError::NotFound), "Trash can't be opened");
        assert_eq!(d.files(), 3);
        assert_eq!(purge(&mut d.db, &batch).unwrap().len(), 2);
        d.store.finish_purges(&d.db).unwrap();
        assert_eq!(d.files(), 1);
        assert_eq!(d.current(&other), b"three");
        assert_eq!(count(&d.db, "SELECT count(*) FROM document_version", []).unwrap(), 1);
    }

    #[test]
    fn failed_replacement_keeps_the_earlier_version_current() {
        let mut d = desk();
        let id = d.put("a.txt", b"one", &[]);
        let staged = d.store.stage_from(&b"two"[..], &|| true).unwrap();
        // The place for the new file is taken, so it can't be stored.
        fs::create_dir_all(d.dir.path().join("files").join(&staged.file).join("x")).unwrap();
        assert!(replace(&mut d.db, &d.store, &id, &staged, "a.txt", None).is_err());
        assert_eq!(
            replace(&mut d.db, &d.store, &id, &staged, "a.txt", Some(99)).err(),
            Some(AppError::Conflict)
        );
        assert_eq!(d.current(&id), b"one");
        assert_eq!(get(&d.db, &id).unwrap().versions.len(), 1);
    }

    #[test]
    fn renaming_a_folder_with_underscores_renames_only_that_folder() {
        let mut d = desk();
        let wanted = d.folder("a_b", None);
        d.folder("aXb", None);
        d.folder("a_b_c", None);
        save_folder(&mut d.db, Some(wanted), row! { "name" => "new_name" }, None).unwrap();
        let names: Vec<_> = rows(&d.db, FOLDERS, [])
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["a_b_c", "aXb", "new_name"]);
    }

    #[test]
    fn folders_nest_without_loops_or_twins() {
        let mut d = desk();
        let a = d.folder("A", None);
        let b = d.folder("B", Some(&a));
        let c = d.folder("A", Some(&b));
        let mut into = |id: &str, parent: &str| {
            save_folder(&mut d.db, Some(id.into()), row! { "parent_id" => parent }, None)
        };
        assert!(into(&a, &c).is_err());
        assert!(into(&a, &a).is_err());
        assert!(into(&c, "missing").is_err());
        assert_eq!(
            save_folder(&mut d.db, None, row! { "name" => "a" }, None).err(),
            Some(AppError::Conflict)
        );
        assert!(save_folder(&mut d.db, None, row! { "name" => "" }, None).is_err());
        assert!(save_folder(&mut d.db, None, Row::new(), None).is_err());
        assert!(
            save_folder(&mut d.db, Some(c.clone()), row! { "parent_id" => Value::Null }, None).is_err(),
            "twin"
        );
        let moved = row! { "parent_id" => Value::Null, "name" => "C" };
        save_folder(&mut d.db, Some(c), moved, None).unwrap();
    }

    #[test]
    fn moving_documents_keeps_their_links() {
        let mut d = desk();
        let customer = d.record("customer", row! { "name" => "Ann" });
        let id = d.put("a", b"a", &[customer]);
        let folder = d.folder("F", None);
        bulk(&mut d.db, vec![id.clone()], row! { "folder_id" => folder }).unwrap();
        let record = get(&d.db, &id).unwrap().record;
        assert_eq!(record["folder_id"], folder);
        assert_eq!(record["links"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn deleting_a_folder_moves_its_contents_up_or_to_trash() {
        for contents in ["up", "trash"] {
            let mut d = desk();
            let top = d.folder("Top", None);
            let folder = d.folder("F", Some(&top));
            let child = d.folder("Child", Some(&folder));
            let (inside, below, outside) =
                (d.put("i", b"i", &[]), d.put("b", b"b", &[]), d.put("o", b"o", &[]));
            bulk(&mut d.db, vec![inside.clone()], row! { "folder_id" => folder }).unwrap();
            bulk(&mut d.db, vec![below.clone()], row! { "folder_id" => child }).unwrap();
            let preview = preview_folder(&d.db, &folder).unwrap();
            assert_eq!(preview, json!({ "inside": 2, "folders": 1, "documents": 2 }));
            let batch = delete_folder(&mut d.db, &folder, contents).unwrap().batch;
            if contents == "up" {
                assert_eq!(live(&d.db, "document", &inside).unwrap()["folder_id"], top);
                assert_eq!(live(&d.db, "folder", &child).unwrap()["parent_id"], top);
                assert_eq!(live(&d.db, "document", &below).unwrap()["folder_id"], child);
            } else {
                assert_eq!(d.names(), ["o"]);
                assert!(live(&d.db, "folder", &child).is_err());
            }
            assert!(live(&d.db, "document", &outside).is_ok());
            undo(&mut d.db, &batch).unwrap();
            assert_eq!(live(&d.db, "document", &inside).unwrap()["folder_id"], folder);
            assert_eq!(live(&d.db, "folder", &child).unwrap()["parent_id"], folder);
        }
        let mut d = desk();
        let folder = d.folder("F", None);
        assert!(delete_folder(&mut d.db, &folder, "erase").is_err());
        assert!(live(&d.db, "folder", &folder).is_ok());
    }

    #[test]
    fn restored_document_survives_the_loss_of_its_folder() {
        let mut d = desk();
        let folder = d.folder("F", None);
        let id = d.put("a", b"a", &[]);
        bulk(&mut d.db, vec![id.clone()], row! { "folder_id" => folder }).unwrap();
        let document = delete(&mut d.db, vec![id.clone()]).unwrap().batch;
        let gone = delete_folder(&mut d.db, &folder, "up").unwrap().batch;
        restore(&mut d.db, &document).unwrap();
        assert!(get(&d.db, &id).unwrap().record["folder_id"].is_null(), "the folder is in Trash");
        purge(&mut d.db, &gone).unwrap();
        assert!(get(&d.db, &id).unwrap().record["folder_id"].is_null());
    }

    #[test]
    fn bulk_actions_change_exactly_the_given_documents() {
        let mut d = desk();
        let ids: Vec<String> = (0..4).map(|i| d.put(&format!("{i}"), &[i], &[])).collect();
        let chosen = vec![ids[0].clone(), ids[2].clone(), ids[0].clone()];
        let receipt = bulk(&mut d.db, chosen.clone(), row! { "category" => "Medical" }).unwrap();
        let categories = |d: &Desk| -> Vec<String> {
            list(&d.db, None).unwrap().iter().map(|r| r["category"].as_str().unwrap().to_owned()).collect()
        };
        assert_eq!(categories(&d), ["Medical", "general", "Medical", "general"]);
        undo(&mut d.db, &receipt.batch).unwrap();
        assert_eq!(categories(&d), ["general"; 4]);
        // One bad id, an empty choice or another field changes nothing.
        assert!(bulk(&mut d.db, vec![ids[0].clone(), "x".into()], row! { "category" => "M" }).is_err());
        assert!(delete(&mut d.db, vec![ids[0].clone(), "x".into()]).is_err());
        assert!(bulk(&mut d.db, vec![], row! { "category" => "M" }).is_err());
        assert!(bulk(&mut d.db, vec![ids[0].clone()], row! { "name" => "M" }).is_err());
        assert!(delete(&mut d.db, vec![]).is_err());
        assert_eq!(categories(&d), ["general"; 4]);
        delete(&mut d.db, chosen).unwrap();
        assert_eq!(d.names(), ["1", "3"]);
        delete(&mut d.db, vec![ids[1].clone()]).unwrap();
        assert_eq!(d.names(), ["3"]);
    }

    #[test]
    fn deleting_moves_links_too_and_undo_brings_both_back() {
        let mut d = desk();
        let customer = d.record("customer", row! { "name" => "Ann" });
        let id = d.put("a", b"a", &[customer]);
        let receipt = delete(&mut d.db, vec![id.clone()]).unwrap();
        undo(&mut d.db, &receipt.batch).unwrap();
        assert_eq!(get(&d.db, &id).unwrap().record["links"].as_array().unwrap().len(), 1);
        assert_eq!(d.current(&id), b"a");
    }

    #[test]
    fn categories_differ_by_more_than_case() {
        let mut d = desk();
        let (a, b) = (d.put("a", b"a", &[]), d.put("b", b"b", &[]));
        save(&mut d.db, &a, row! { "category" => "Field notes" }, None).unwrap();
        save(&mut d.db, &b, row! { "category" => "FIELD NOTES" }, None).unwrap();
        assert_eq!(get(&d.db, &b).unwrap().record["category"], "Field notes");
        assert!(save(&mut d.db, &b, row! { "category" => "" }, None).is_err());
        assert_eq!(save(&mut d.db, &b, row! { "name" => "c" }, Some(1)).err(), Some(AppError::Conflict));
    }

    #[test]
    fn type_comes_from_content() {
        for (bytes, name, want) in [
            (&b"%PDF-1.7"[..], "a.txt", "application/pdf"),
            (b"see %PDF- in the manual", "a.txt", "text/plain"),
            (b"\x89PNG\r\n\x1a\n..", "a.pdf", "image/png"),
            (b"\xff\xd8\xff\xe0", "a", "image/jpeg"),
            (b"GIF89a", "a", "image/gif"),
            (b"RIFF\0\0\0\0WEBP", "a", "image/webp"),
            (b"\0\0\0\x18ftypheic", "a", "image/heic"),
            (b"# Title", "a.MD", "text/markdown"),
            (b"{}", "a.json", "application/json"),
            (b"a,b", "a.csv", "text/csv"),
            (b"<html><script>", "a.html", "text/plain"),
            (b"<svg onload=x>", "a.svg", "text/plain"),
            (b"MZ\0\0", "a.txt", "application/octet-stream"),
            (b"caf\xc3", "a.txt", "text/plain"),
            (b"\xffbad", "a.txt", "application/octet-stream"),
            (b"", "a.txt", "text/plain"),
        ] {
            assert_eq!(mime(bytes, name), want, "{name}");
        }
        assert!(mime(b"PK\x03\x04\0", "a.docx").contains("wordprocessing"));
        assert!(!can_preview(mime(b"PK\x03\x04\0", "a.docx"), 1));
        assert!(
            can_preview("application/pdf", PREVIEW_OTHER)
                && !can_preview("application/pdf", PREVIEW_OTHER + 1)
        );
        assert!(!can_preview("text/plain", PREVIEW_TEXT + 1));
    }

    #[test]
    fn exported_names_are_safe_and_distinct() {
        assert_eq!(file_name("../../a:b.pdf", "application/pdf"), "_.._a_b.pdf");
        assert_eq!(file_name("..", "image/png"), "Document.png");
        assert_eq!(file_name(".hidden", "x"), "hidden");
        assert_eq!(file_name("Rx list", "application/pdf"), "Rx list.pdf");
        let long = file_name(&format!("{}.pdf", "é".repeat(195)), "application/pdf");
        assert!(long.len() <= 200 && long.ends_with(".pdf"));
        let names = ["a.pdf", "A.pdf", "a 2.pdf", "b"].map(str::to_owned).to_vec();
        assert_eq!(distinct(names), ["a.pdf", "A 2.pdf", "a 2 2.pdf", "b"]);
    }

    #[test]
    fn damaged_file_gives_no_content() {
        let mut d = desk();
        let id = d.put("a.txt", &vec![b'x'; 600_000], &[]);
        let version =
            live(&d.db, "document", &id).unwrap()["current_version_id"].as_str().unwrap().to_owned();
        let path = fs::read_dir(d.dir.path().join("files")).unwrap().next().unwrap().unwrap().path();
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(path, bytes).unwrap();
        assert_eq!(d.bytes(&version), Err(AppError::Damaged));
    }

    /// The whole way in and out, through a real vault.
    #[test]
    fn choose_prepare_add_export_and_lock() {
        let home = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(home.path().to_owned()).unwrap();
        vault.create("orchard teacup sunday").unwrap();
        let shared = Shared {
            vault: Mutex::new(vault),
            activity: Mutex::new(Instant::now()),
            epoch: AtomicU64::new(0),
            window: AtomicU64::new(0),
        };
        let outside = tempfile::tempdir().unwrap();
        let mut paths = vec![];
        for i in 0..4 {
            let path = outside.path().join(format!("{i}.txt"));
            fs::write(&path, format!("synthetic content {i}")).unwrap();
            paths.push(path);
        }
        let big = outside.path().join("big.mov");
        fs::File::create(&big).unwrap().set_len(store::MAX_SIZE + 1).unwrap();
        paths.push(big);

        // Five files, and one is too large.
        let picked = receive(&shared, 0, paths).unwrap();
        let states: Vec<_> = picked.iter().map(|p| prepare(&shared, 0, &p.token).unwrap().state).collect();
        assert_eq!(states, ["ready", "ready", "ready", "ready", "too_large"]);
        assert!(
            list(shared.vault().require_open().unwrap(), None).unwrap().is_empty(),
            "nothing is listed yet"
        );
        let file =
            |p: &Picked| NewFile { token: p.token.clone(), patch: row! { "name" => p.name }, keep: false };
        assert!(add_prepared(&shared, 0, vec![file(&picked[0]), file(&picked[0])], &[]).is_err());
        assert!(add_prepared(&shared, 0, vec![file(&picked[4])], &[]).is_err());
        add_prepared(&shared, 0, picked[..4].iter().map(file).collect(), &[]).unwrap();
        assert!(add_prepared(&shared, 0, vec![file(&picked[0])], &[]).is_err(), "a token works once");
        let found = list(shared.vault().require_open().unwrap(), None).unwrap();
        assert_eq!(found.len(), 4);
        assert_eq!(fs::read(outside.path().join("0.txt")).unwrap(), b"synthetic content 0");

        // Content that exists already names its document. So does content in the same list.
        let copies = [
            outside.path().join("copy.txt"),
            outside.path().join("new.txt"),
            outside.path().join("new 2.txt"),
        ];
        fs::write(&copies[0], "synthetic content 0").unwrap();
        fs::write(&copies[1], "new").unwrap();
        fs::write(&copies[2], "new").unwrap();
        let again = receive(&shared, 0, copies.to_vec()).unwrap();
        let same: Vec<_> = again.iter().map(|p| prepare(&shared, 0, &p.token).unwrap().same).collect();
        assert_eq!(same[0].as_ref().unwrap()["id"], found[0]["id"]);
        assert!(same[1].is_none());
        assert_eq!(same[2].as_ref().unwrap(), &json!({ "id": null, "name": "new.txt" }));

        // Export writes only the chosen versions, once for each confirmation.
        let target = tempfile::tempdir().unwrap();
        let ids: Vec<String> = found[..2].iter().map(|r| r["id"].as_str().unwrap().to_owned()).collect();
        let versions = current_versions(shared.vault().require_open().unwrap(), ids).unwrap();
        let plan = plan_export(&shared, 0, versions.clone(), target.path().to_owned()).unwrap();
        assert!(plan.clashes.is_empty());
        let report = run_export(&shared, 0, &plan.token, Clash::Refuse).unwrap();
        assert_eq!(report, Exported { done: 2, failed: vec![] });
        assert!(run_export(&shared, 0, &plan.token, Clash::Refuse).is_err());
        assert_eq!(fs::read_dir(target.path()).unwrap().count(), 2);
        let plan = plan_export(&shared, 0, versions.clone(), target.path().to_owned()).unwrap();
        assert_eq!(plan.clashes, ["0.txt", "1.txt"]);
        assert_eq!(run_export(&shared, 0, &plan.token, Clash::Refuse).unwrap().failed.len(), 2);

        // A lock request stops work that was already running, and locking clears the desk.
        shared.epoch.fetch_add(1, Ordering::SeqCst);
        assert_eq!(prepare(&shared, 0, &again[0].token).err(), Some(AppError::Locked));
        assert_eq!(receive(&shared, 0, vec![]).err(), Some(AppError::Locked));
        shared.vault().lock();
        assert_eq!(add_prepared(&shared, 1, vec![file(&again[1])], &[]).err(), Some(AppError::Locked));
        assert_eq!(run_export(&shared, 1, "x", Clash::Refuse).err(), Some(AppError::Locked));
        assert_eq!(fs::read_dir(home.path().join("vault/staged")).unwrap().count(), 0);

        // Files left by a crash are cleaned up at the next unlock.
        fs::write(home.path().join("vault/staged/half"), b"x").unwrap();
        let stray = home.path().join("vault/files").join("a".repeat(32));
        fs::write(&stray, b"x").unwrap();
        shared.vault().unlock_passphrase("orchard teacup sunday").unwrap();
        assert_eq!(fs::read_dir(home.path().join("vault/staged")).unwrap().count(), 0);
        assert!(!stray.exists());
        assert_eq!(fs::read_dir(home.path().join("vault/quarantine")).unwrap().count(), 1);
        let mut vault = shared.vault();
        let (db, store, _) = vault.workspace().unwrap();
        let c = content(db, &versions[0]).unwrap();
        assert_eq!(store.read(&c.file, &c.wrapped, c.size, &|| true).unwrap(), b"synthetic content 0");
    }

    #[test]
    fn dropped_paths_are_given_once_and_forgotten_on_lock() {
        dropped(Some(vec!["/tmp/a".into()]));
        assert_eq!(take_dropped().len(), 1);
        assert!(take_dropped().is_empty());
        dropped(Some(vec!["/tmp/a".into()]));
        dropped(None);
        assert!(take_dropped().is_empty());
    }
}
