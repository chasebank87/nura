use std::sync::atomic::Ordering;

use rusqlite::params;
use serde::Serialize;
use tauri::ipc::Response;

use super::{
    Mode, PROGRESS, Turn,
    accept::{self, Choice, Outcome, Totals},
    add, alive, check, current,
    fields::Extra,
    fill::{self, Plan},
    from_json,
    layout::{self, Columns, LeftOut, Manual, Word},
    load, picture, pictures,
    records::{self, Decision, Detail, Difference, GroupView, SEEN, Summary, UnreadLine},
    tidy, vision,
};
use crate::{
    app::{App, LongWork, Shared, blocking, read, write},
    error::{AppError, Reason, Result, invalid},
};

#[derive(Serialize)]
pub struct PageView {
    id: String,
    name: String,
    state: String,
    width: Option<i64>,
    height: Option<i64>,
    /// Clockwise, until it is read again.
    turn: i64,
    /// Scanned and added before.
    seen: bool,
    /// The same page is in this scan twice.
    twin: bool,
    unclear: bool,
    manual: bool,
    /// The columns that were found on a spreadsheet print.
    pub columns: Option<Columns>,
    /// Where the picture shows a protected number, so the screen can cover it.
    hidden: Vec<[f64; 4]>,
}

#[derive(Serialize)]
pub struct Status {
    started: bool,
    /// What the scan is for, when one is started.
    pub mode: Option<Mode>,
    running: bool,
    pub pages: Vec<PageView>,
    pub groups: Vec<GroupView>,
    left_out: Vec<LeftOut>,
    pub totals: Totals,
}

fn covers(words: Option<String>) -> Vec<[f64; 4]> {
    let words: Vec<Word> = words.and_then(|w| from_json(&w).ok()).unwrap_or_default();
    words.iter().filter(|w| w.hidden).map(|w| [w.x, w.y, w.w, w.h]).collect()
}

pub(super) fn status(shared: &Shared) -> Result<Status> {
    let mut vault = shared.vault();
    tidy(&mut vault)?;
    let db = vault.require_open()?;
    let mut out = Status {
        started: current(db)?.is_some(),
        mode: super::mode(db)?,
        running: PROGRESS.running.load(Ordering::SeqCst),
        pages: vec![],
        groups: records::groups(db)?,
        left_out: vec![],
        totals: accept::totals(db)?,
    };
    if !out.started {
        return Ok(out);
    }
    let (left, unclear): (String, String) =
        db.query_row("SELECT left_out, unclear FROM scan", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    out.left_out = from_json(&left)?;
    let unclear: Vec<String> = from_json(&unclear)?;
    out.pages = db
        .prepare(&format!(
            r#"SELECT p.id, p.name, p.state, p.width, p.height, p.turn, {SEEN}, EXISTS (SELECT 1 FROM scan_page o
                WHERE o.id <> p.id AND (o.source_hash = p.source_hash OR o.text_hash = p.text_hash)), p.manual IS NOT NULL,
                CASE WHEN instr(p.words, '"hidden":true') > 0 THEN p.words END, p.columns
             FROM scan_page p ORDER BY p.position"#
        ))?
        .query_map([], |r| {
            let id: String = r.get(0)?;
            Ok(PageView {
                unclear: unclear.contains(&id),
                hidden: covers(r.get::<_, Option<String>>(9)?),
                id,
                name: r.get(1)?,
                state: r.get(2)?,
                width: r.get(3)?,
                height: r.get(4)?,
                turn: r.get(5)?,
                seen: r.get(6)?,
                twin: r.get(7)?,
                manual: r.get(8)?,
                columns: r.get::<_, Option<String>>(10)?.and_then(|c| from_json(&c).ok()),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(out)
}

#[tauri::command]
pub async fn scan_status(shared: App<'_>) -> Result<Status> {
    blocking(&shared, |s, _| status(s)).await
}

#[tauri::command]
pub async fn scan_start(shared: App<'_>, confirmed: bool, mode: Option<String>) -> Result<()> {
    write(&shared, move |db| super::start(db, confirmed, Mode::parse(mode.as_deref())?)).await
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Added {
    pub pages: usize,
    /// Why this file was left out. Other pages stay.
    pub problem: Option<&'static str>,
}

/// Adds one file or one picture from a device.
pub(super) fn add_one(shared: &Shared, epoch: u64, name: &str, bytes: Result<&[u8]>) -> Result<Added> {
    let refused = |problem| Ok(Added { pages: 0, problem: Some(problem) });
    match bytes.and_then(|b| add(shared, epoch, name, b)) {
        Ok(pages) => Ok(Added { pages, problem: None }),
        Err(AppError::Invalid { field: "pages", .. }) => refused("too_many"),
        Err(AppError::Invalid { reason: Reason::TooLong, .. }) => refused("too_large"),
        Err(AppError::Invalid { reason: Reason::NotAllowed, .. }) => refused("unreadable"),
        Err(AppError::Invalid { .. }) => refused("not_a_page"),
        Err(AppError::TouchCancelled) => refused("stopped"),
        Err(error) => Err(error),
    }
}

/// Adds a file from the system panel or a drop. The page has only its token.
#[tauri::command]
pub async fn scan_add(shared: App<'_>, token: String) -> Result<Added> {
    blocking(&shared, move |s, epoch| {
        let _turn = Turn::take()?;
        let _work = LongWork::begin();
        let waiting = {
            let mut vault = s.vault();
            super::require(vault.require_open()?)?;
            vault.workspace()?.2.waiting.remove(&token).ok_or(AppError::NotFound)?
        };
        let bytes = load(&waiting.path);
        let result = add_one(s, epoch, &waiting.name, bytes.as_ref().map(|b| &b[..]).map_err(|e| *e));
        s.touch_activity();
        result
    })
    .await
}

/// Hands a scan to another device as one PDF document (owner decision 10). The pages go in as they are,
/// with protected numbers painted over, the same as pages kept when a scan finishes. The scan stays.
pub(super) fn send(shared: &Shared, epoch: u64, name: &str) -> Result<crate::records::Receipt> {
    let name = name.trim();
    if name.is_empty() {
        return invalid("name", Reason::Required);
    }
    let _turn = Turn::take()?;
    let _work = LongWork::begin();
    let (pages, from, to) = {
        let mut vault = shared.vault();
        let (from, to) = (pictures(&mut vault)?, vault.workspace()?.1.clone());
        let db = vault.require_open()?;
        super::require(db)?;
        let ids: Vec<String> = db
            .prepare("SELECT id FROM scan_page ORDER BY position")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut pages = vec![];
        for id in &ids {
            if let Some(page) = picture(db, "id = ?1", params![id])? {
                let words = db.query_row("SELECT words FROM scan_page WHERE id = ?1", [id], |r| r.get(0))?;
                pages.push((page, covers(words)));
            }
        }
        (pages, from, to)
    };
    if pages.is_empty() {
        return invalid("pages", Reason::Required);
    }
    let live = alive(shared, epoch);
    // A page that fails stops the PDF. Its own error, such as a lock, is the one the page hears.
    let failed = std::cell::Cell::new(None);
    let io = |e: AppError| {
        failed.set(Some(e));
        std::io::Error::other("page")
    };
    let pdf = super::paper::Pdf::new(pages.len(), |i| {
        let (page, hidden) = &pages[i];
        let read = from.read(&page.file, &page.wrapped, page.size, &live).map_err(io)?;
        let mut jpeg = zeroize::Zeroizing::new(read);
        if !hidden.is_empty() {
            jpeg = vision::cover(&jpeg, hidden).map_err(io)?;
        }
        Ok(super::paper::Page { jpeg, turn: i64::from(page.turn) })
    });
    let staged = to.stage_from(pdf, &live).map_err(|e| failed.take().unwrap_or(e))?;
    let mut vault = shared.vault();
    check(shared, epoch)?;
    let (db, store, _) = vault.workspace()?;
    crate::records::documents::add_staged(db, store, &staged, name)
}

#[tauri::command]
pub async fn scan_send(shared: App<'_>, name: String) -> Result<crate::records::Receipt> {
    blocking(&shared, move |s, epoch| send(s, epoch, &name)).await
}

/// Adds the pages of a document, such as a scan sent from an iPhone. A file still in iCloud fails with
/// `not_downloaded`, and the page asks for it first.
#[tauri::command]
pub async fn scan_add_document(shared: App<'_>, version: String) -> Result<Added> {
    blocking(&shared, move |s, epoch| {
        let _turn = Turn::take()?;
        let _work = LongWork::begin();
        super::require(s.vault().require_open()?)?;
        let (name, bytes) = crate::records::documents::read_version(s, epoch, &version)?;
        let result = add_one(s, epoch, &name, Ok(&bytes));
        s.touch_activity();
        result
    })
    .await
}

/// A page picture, in memory only.
#[tauri::command]
pub async fn scan_page_image(shared: App<'_>, page: String) -> Result<Response> {
    blocking(&shared, move |s, epoch| {
        let (found, store) = {
            let mut vault = s.vault();
            let found = picture(vault.require_open()?, "id = ?1", [&page])?.ok_or(AppError::NotFound)?;
            (found, pictures(&mut vault)?)
        };
        store.read(&found.file, &found.wrapped, found.size, &alive(s, epoch)).map(Response::new)
    })
    .await
}

#[tauri::command]
pub async fn scan_page_move(shared: App<'_>, page: String, to: usize) -> Result<()> {
    blocking(&shared, move |s, _| {
        let _turn = Turn::take()?;
        let mut vault = s.vault();
        let db = vault.require_open_mut()?;
        super::move_page(db, &page, to)?;
        records::rebuild(db)
    })
    .await
}

#[tauri::command]
pub async fn scan_page_turn(shared: App<'_>, page: String) -> Result<()> {
    blocking(&shared, move |s, _| {
        let _turn = Turn::take()?;
        let mut vault = s.vault();
        let db = vault.require_open_mut()?;
        super::turn(db, &page)?;
        records::rebuild(db)
    })
    .await
}

#[tauri::command]
pub async fn scan_page_remove(shared: App<'_>, page: String) -> Result<()> {
    blocking(&shared, move |s, _| {
        let _turn = Turn::take()?;
        let mut vault = s.vault();
        let file = super::remove_page(vault.require_open()?, &page)?;
        pictures(&mut vault)?.discard(&file)?;
        records::rebuild(vault.require_open_mut()?)
    })
    .await
}

#[tauri::command]
pub async fn scan_read(shared: App<'_>) -> Result<()> {
    blocking(&shared, |s, epoch| {
        let result = super::read(s, epoch);
        s.touch_activity();
        result
    })
    .await
}

#[tauri::command]
pub fn scan_stop() {
    PROGRESS.stop.store(true, Ordering::SeqCst);
    vision::halt(true);
    vision::stop_scan();
}

#[derive(Serialize)]
pub struct Running {
    running: bool,
    done: u64,
    total: u64,
}

/// The page polls this, so it is not user activity.
#[tauri::command]
pub fn scan_progress() -> Running {
    Running {
        running: PROGRESS.running.load(Ordering::SeqCst),
        done: PROGRESS.done.load(Ordering::Relaxed),
        total: PROGRESS.total.load(Ordering::Relaxed),
    }
}

#[derive(Serialize)]
pub struct LineView {
    text: String,
    y: f64,
    words: Vec<Word>,
}

/// The lines of a page, for marking records by hand.
#[tauri::command]
pub async fn scan_lines(shared: App<'_>, page: String) -> Result<(Vec<LineView>, Option<Manual>)> {
    read(&shared, move |db| {
        let (words, manual): (Option<String>, Option<String>) = db
            .query_row("SELECT words, manual FROM scan_page WHERE id = ?1", [&page], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(|_| AppError::NotFound)?;
        let words: Vec<Word> = words.as_deref().map(from_json).transpose()?.unwrap_or_default();
        let lines = layout::lines(&words)
            .into_iter()
            .map(|l| LineView { text: layout::line_text(&l), y: l.y, words: l.words })
            .collect();
        Ok((lines, manual.as_deref().map(from_json).transpose()?))
    })
    .await
}

/// Uses columns and rows that the user marked. Without any, the app looks for them itself again.
#[tauri::command]
pub async fn scan_mark(shared: App<'_>, page: String, manual: Option<Manual>) -> Result<()> {
    write(&shared, move |db| super::set_manual(db, &[page], manual.as_ref())).await
}

#[tauri::command]
pub async fn scan_match(
    shared: App<'_>,
    signature: String,
    mapping: Vec<Option<String>>,
    extra: Option<Extra>,
) -> Result<()> {
    write(&shared, move |db| records::matched(db, &signature, &mapping, extra.as_ref())).await
}

/// The user looked at the columns over the pictures of these pages.
#[tauri::command]
pub async fn scan_columns(shared: App<'_>, pages: Vec<String>) -> Result<()> {
    write(&shared, move |db| records::columns_fit(db, &pages)).await
}

/// Printed lines that the reader saw nothing on.
#[tauri::command]
pub async fn scan_unread(shared: App<'_>) -> Result<Vec<UnreadLine>> {
    read(&shared, records::unread).await
}

#[tauri::command]
pub async fn scan_unread_decide(shared: App<'_>, id: String, decision: Option<String>) -> Result<()> {
    write(&shared, move |db| records::decide_line(db, &id, decision.as_deref())).await
}

/// Puts lines together as one person, or takes one line out.
#[tauri::command]
pub async fn scan_join(shared: App<'_>, id: String, with: Option<String>) -> Result<()> {
    write(&shared, move |db| records::join(db, &id, with.as_deref())).await
}

#[tauri::command]
pub async fn scan_policy(
    shared: App<'_>,
    id: String,
    action: Option<String>,
    fields: Vec<String>,
) -> Result<()> {
    write(&shared, move |db| records::choose_policy(db, &id, action.as_deref(), &fields)).await
}

#[tauri::command]
pub async fn scan_records(shared: App<'_>) -> Result<Vec<Summary>> {
    read(&shared, records::summaries).await
}

#[tauri::command]
pub async fn scan_record(shared: App<'_>, id: String) -> Result<Detail> {
    read(&shared, move |db| records::detail(db, &id)).await
}

#[tauri::command]
pub async fn scan_differences(shared: App<'_>, id: String, customer: String) -> Result<Vec<Difference>> {
    read(&shared, move |db| records::differences(db, &records::one(db, &id)?, &customer)).await
}

#[tauri::command]
pub async fn scan_edit(shared: App<'_>, id: String, field: String, value: Option<String>) -> Result<()> {
    write(&shared, move |db| records::edit(db, &id, &field, value.as_deref())).await
}

#[tauri::command]
pub async fn scan_settle(shared: App<'_>, id: String, field: String, right: bool) -> Result<()> {
    write(&shared, move |db| records::settle(db, &id, &field, right)).await
}

#[tauri::command]
pub async fn scan_decide(shared: App<'_>, id: String, decision: Decision) -> Result<()> {
    write(&shared, move |db| records::decide(db, &id, decision)).await
}

#[tauri::command]
pub async fn scan_approve_clear(shared: App<'_>, expected: usize) -> Result<()> {
    write(&shared, move |db| records::approve_clear(db, expected)).await
}

pub(super) fn finish(shared: &Shared, epoch: u64, choice: &Choice) -> Result<Outcome> {
    keeping(shared, epoch, choice, Mode::Add, |db, to, kept| accept::accept(db, to, choice, kept))
}

/// Writes what a scan decided in one step. Pages that stay as documents are read and covered first, before
/// the vault is held, and a lock that came in meanwhile stops it before anything is written.
fn keeping(
    shared: &Shared,
    epoch: u64,
    choice: &Choice,
    mode: Mode,
    work: impl FnOnce(&mut rusqlite::Connection, &crate::vault::store::Store, &[accept::Kept]) -> Result<Outcome>,
) -> Result<Outcome> {
    let _turn = Turn::take()?;
    let _work = LongWork::begin();
    let (pages, from, to) = {
        let mut vault = shared.vault();
        let (from, to) = (pictures(&mut vault)?, vault.workspace()?.1.clone());
        let db = vault.require_open()?;
        super::only(db, mode)?;
        let day = crate::records::today();
        let ids: Vec<String> = db
            .prepare("SELECT id FROM scan_page ORDER BY position")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut pages = vec![];
        let flags = if choice.finish && choice.keep { records::allowance_spots(db)? } else { vec![] };
        for (number, id) in ids.iter().enumerate() {
            if let Some(page) = picture(db, "id = ?1", params![id])? {
                let words = db.query_row("SELECT words FROM scan_page WHERE id = ?1", [id], |r| r.get(0))?;
                let mut hidden = covers(words);
                // The allowance is health information, and a kept page is a document that anyone may open.
                hidden.extend(flags.iter().filter(|s| s.page == *id).map(|s| [s.x, s.y, s.w, s.h]));
                pages.push((format!("Scan {day}, page {}", number + 1), page, hidden));
            }
        }
        (pages, from, to)
    };
    let files: Vec<String> = pages.iter().map(|(_, p, _)| p.file.clone()).collect();
    let kept = if choice.finish && choice.keep {
        accept::keep(pages, &from, &to, &alive(shared, epoch))?
    } else {
        vec![]
    };
    let mut vault = shared.vault();
    check(shared, epoch)?;
    let db = vault.require_open_mut()?;
    let outcome = work(db, &to, &kept)?;
    crate::reminders::sync(db, false);
    if outcome.finished {
        // The records are safe by now. A picture that can't go is removed by `tidy` later.
        for file in files {
            let _ = from.discard(&file);
        }
    }
    Ok(outcome)
}

#[tauri::command]
pub async fn scan_finish(shared: App<'_>, status: String, keep: bool, finish: bool) -> Result<Outcome> {
    blocking(&shared, move |s, epoch| {
        let result = self::finish(s, epoch, &Choice { status, keep, finish });
        s.touch_activity();
        result
    })
    .await
}

/// Brings the decisions of a fill scan up to date and says what Nura would fill.
#[tauri::command]
pub async fn scan_fill_review(shared: App<'_>) -> Result<Plan> {
    write(&shared, |db| {
        // Every decision changes together, or none does.
        let tx = db.transaction()?;
        fill::refresh(&tx)?;
        let plan = fill::plan(&tx)?;
        tx.commit()?;
        Ok(plan)
    })
    .await
}

/// One answer about a printed person: the same person or not, and which differences to take from paper.
/// `version` is the customer's version that the review showed.
#[derive(serde::Deserialize, Debug)]
pub struct Step {
    pub id: String,
    pub target: Option<String>,
    pub state: String,
    #[serde(default)]
    pub used: Vec<String>,
    #[serde(default)]
    pub version: Option<i64>,
}

/// Most answers that one tap sends together.
const STEPS: usize = 200;

/// Answers for one tap, all of them or none, and what Nura would fill then. Skipping a person printed on several
/// rows, or choosing between two rows, is one call.
#[tauri::command]
pub async fn scan_fill_decide(shared: App<'_>, steps: Vec<Step>) -> Result<Plan> {
    if steps.is_empty() || steps.len() > STEPS {
        return invalid("steps", Reason::NotAllowed);
    }
    write(&shared, move |db| {
        let tx = db.transaction()?;
        for step in &steps {
            fill::decide(&tx, &step.id, step.target.as_deref(), &step.state, &step.used, step.version)?;
        }
        let plan = fill::plan(&tx)?;
        tx.commit()?;
        Ok(plan)
    })
    .await
}

pub(super) fn fill_apply(shared: &Shared, epoch: u64, expected: usize, choice: &Choice) -> Result<Outcome> {
    keeping(shared, epoch, choice, Mode::Fill, |db, to, kept| accept::fill(db, to, choice, kept, expected))
}

/// Fills every approved customer in one undoable step. `expected` is the count on the button.
#[tauri::command]
pub async fn scan_fill_apply(shared: App<'_>, expected: usize, keep: bool, finish: bool) -> Result<Outcome> {
    let outcome = blocking(&shared, move |s, epoch| {
        let result = fill_apply(s, epoch, expected, &Choice { status: "lead".into(), keep, finish });
        s.touch_activity();
        result
    })
    .await?;
    // The other devices get the filled values at once.
    crate::sync::worker::poke();
    Ok(outcome)
}

pub(super) fn discard(shared: &Shared) -> Result<()> {
    let turn = Turn::take()?;
    let mut vault = shared.vault();
    let files: Vec<String> = vault
        .require_open()?
        .prepare("SELECT file FROM scan_page")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    super::forget(vault.require_open()?)?;
    // `tidy` keeps files while older records are in use, and a discarded scan has to go.
    let store = pictures(&mut vault)?;
    for file in files {
        let _ = store.discard(&file);
    }
    drop(turn);
    tidy(&mut vault)
}

#[tauri::command]
pub async fn scan_discard(shared: App<'_>) -> Result<()> {
    blocking(&shared, |s, _| discard(s)).await
}

// Devices

#[derive(Serialize)]
pub struct DevicesView {
    #[serde(flatten)]
    devices: vision::Devices,
    /// Pages that came in with this call.
    added: usize,
    problems: Vec<&'static str>,
}

/// Takes pages that arrived and tells the state. The page polls it only while devices are shown.
#[tauri::command]
pub async fn scan_devices(shared: App<'_>) -> Result<DevicesView> {
    let shared = std::sync::Arc::clone(&shared);
    let epoch = shared.epoch.load(Ordering::SeqCst);
    // Not through `blocking`, because a poll is not user activity.
    tauri::async_runtime::spawn_blocking(move || {
        super::require(shared.vault().require_open()?)?;
        vision::devices_run(true);
        let devices = vision::devices()?;
        // The open document camera covers the page, so its taps don't count. Without this a long camera
        // scan would hit the idle lock, which closes the camera and drops its pages.
        if devices.camera {
            shared.touch_activity();
        }
        // A lock that came in between already stopped the devices, so stop them again.
        if check(&shared, epoch).is_err() {
            vision::devices_run(false);
            return Err(AppError::Locked);
        }
        let mut out = DevicesView { devices, added: 0, problems: vec![] };
        // Reading or adding a file comes first. What arrived waits in memory.
        let Ok(_turn) = Turn::take() else { return Ok(out) };
        while let Some(bytes) = vision::taken() {
            let added = add_one(&shared, epoch, "Scanned page", Ok(&bytes))?;
            out.added += added.pages;
            out.problems.extend(added.problem);
            shared.touch_activity();
        }
        Ok(out)
    })
    .await
    .map_err(|_| AppError::Storage)?
}

#[tauri::command]
pub async fn scan_devices_close(shared: App<'_>) -> Result<()> {
    blocking(&shared, |_, _| {
        vision::devices_run(false);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn scan_scanner_start(shared: App<'_>, id: String) -> Result<()> {
    blocking(&shared, move |s, _| {
        super::require(s.vault().require_open()?)?;
        vision::scan(&id)
    })
    .await
}

#[tauri::command]
pub async fn scan_camera(shared: App<'_>) -> Result<()> {
    blocking(&shared, |s, _| {
        super::require(s.vault().require_open()?)?;
        vision::camera_menu();
        Ok(())
    })
    .await
}
