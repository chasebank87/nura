//! The live eval driver, only in a debug build with the `evals` feature on macOS. It never runs in CI or a
//! release build. Like the pairing driver (`sync/live.rs`), it reads commands from `<data>/eval-cmd`, one per
//! line, and appends what happened to `<data>/eval.log` as JSON lines: counts and file names, never a value.
//!
//! It works only on the synthetic book in its own data folder (`NURA_DATA_DIR`), which `book` creates and
//! marks. Requests go to OpenRouter through the app's own transport, with the key the owner connected in
//! Settings on this Mac. Set a small limit on that key.
//!
//! Commands:
//! - `book <passphrase>` creates the vault, builds the book, turns on the assistant, insights, market news
//!   and web research, and keeps the book's secrets in `<data>/eval-book.json` for the leak check.
//! - `unlock <passphrase>` opens it again after a restart.
//! - `run <out_dir> <model>[,<model>…]` runs every case for each model in both release configs, and writes
//!   `results.jsonl` (one line per case, with the answer in token form) and `summary.md` to `out_dir`.
//! - `cost <out_dir> <model>` measures the §12.6 rows in the restricted config and writes `cost.md`.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use super::{book, cases, cost, run};
use crate::{
    ai::transport,
    app::Shared,
    error::{AppError, Result},
    records::settings,
};

/// The setting `book` writes, without which `run` and `cost` refuse: they never touch a real book.
const SYNTHETIC: &str = "eval.synthetic_book";

pub fn start(shared: Arc<Shared>, data: PathBuf) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let path = data.join("eval-cmd");
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let _ = std::fs::remove_file(&path);
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let verb = line.split_whitespace().next().unwrap_or_default();
                let entry = match command(&shared, &data, line) {
                    Ok(value) => serde_json::json!({ "cmd": verb, "ok": value }),
                    Err(error) => serde_json::json!({ "cmd": verb, "error": error }),
                };
                append(&data.join("eval.log"), &entry.to_string());
            }
        }
    });
}

fn append(path: &Path, line: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

fn synthetic(shared: &Shared) -> Result<()> {
    let marked = shared.vault().require_open().and_then(|db| settings::get(db, SYNTHETIC))?;
    if marked.as_deref() == Some("1") { Ok(()) } else { Err(AppError::NotFound) }
}

fn book_of(data: &Path) -> Result<book::Book> {
    let text = std::fs::read_to_string(data.join("eval-book.json"))?;
    serde_json::from_str(&text).map_err(|_| AppError::Storage)
}

fn runner<'a>(shared: &'a Shared, book: &'a book::Book) -> run::Runner<'a, Shared> {
    run::Runner {
        db: shared,
        transport: run::Recording::new(Arc::new(transport::OpenRouter)),
        catalog: &transport::CATALOG,
        book,
        folder: Some(shared.vault().root().to_path_buf()),
        today: crate::records::today(),
        now: crate::vault::attempts::now() as i64,
    }
}

fn command(shared: &Shared, data: &Path, line: &str) -> Result<serde_json::Value> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let arg = |n: usize| words.get(n).copied().ok_or(AppError::NotFound);
    shared.touch_activity();
    match words[0] {
        "book" => {
            let mut vault = shared.vault();
            vault.create(arg(1)?)?;
            let root = vault.root().to_path_buf();
            let db = vault.require_open_mut()?;
            let built = book::build(db, Some(&root), crate::records::today())?;
            run::prepare(db)?;
            settings::set(db, SYNTHETIC, "1")?;
            let text = serde_json::to_string(&built).map_err(|_| AppError::Storage)?;
            std::fs::write(data.join("eval-book.json"), text)?;
            Ok(serde_json::json!({ "people": built.people.len() }))
        }
        "unlock" => {
            shared.vault().unlock_passphrase(arg(1)?)?;
            Ok(serde_json::Value::Null)
        }
        "run" => {
            synthetic(shared)?;
            let out = PathBuf::from(arg(1)?);
            std::fs::create_dir_all(&out)?;
            let models: Vec<String> = arg(2)?.split(',').map(str::to_owned).collect();
            let book = book_of(data)?;
            let r = runner(shared, &book);
            let all: Vec<&cases::Case> = cases::all().collect();
            let lines = out.join("results.jsonl");
            let results = super::evaluate(&r, &models, &all, &mut |model, s| {
                append(&lines, &super::report::line(model, s).to_string());
            })?;
            std::fs::write(out.join("summary.md"), super::summary(&results))?;
            Ok(serde_json::json!({ "cases": all.len(), "models": models.len() }))
        }
        "cost" => {
            synthetic(shared)?;
            let out = PathBuf::from(arg(1)?);
            std::fs::create_dir_all(&out)?;
            let model = arg(2)?;
            let book = book_of(data)?;
            let r = runner(shared, &book);
            shared.vault().require_open().and_then(|db| run::configure(db, model, true))?;
            let rows = r.costs()?;
            std::fs::write(out.join("cost.md"), cost::table(model, &rows))?;
            Ok(serde_json::json!({ "rows": rows.len() }))
        }
        _ => Err(AppError::NotFound),
    }
}
