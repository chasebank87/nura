//! A driver for the manual two-Mac pairing check, only in a build with the `live` feature (never a
//! release). Each copy of the app reads commands from `<data>/live-cmd`, one per line, runs them through
//! the same functions the Tauri commands call, and appends what happened to `<data>/live.log` as JSON
//! lines. It writes counts and yes or no answers, never a record's contents, and only touches the
//! synthetic vault in its own data folder.
//!
//! Commands: `create <pass>`, `unlock <pass>`, `lock`, `turn_on`, `add <name> [ssn]`, `offer`,
//! `poll`, `confirm <code>`, `join <file>`, `join_poll`, `finish <pass>`, `passphrase <old> <new>`,
//! `report [ssn]`, `doc <path> <name>`, `docs`, `purge_docs <pass>`, `pieces`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use super::{bridge, commands, hlc, keyring, worker};
use crate::{
    app::Shared,
    error::{AppError, Result},
    records::{self, protected},
    row,
};

pub fn start(shared: Arc<Shared>, data: PathBuf) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let path = data.join("live-cmd");
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let _ = std::fs::remove_file(&path);
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let result = run(&shared, &data, line);
                let verb = line.split_whitespace().next().unwrap_or_default();
                let entry = match result {
                    Ok(value) => serde_json::json!({ "at": hlc::wall_ms(), "cmd": verb, "ok": value }),
                    Err(error) => serde_json::json!({ "at": hlc::wall_ms(), "cmd": verb, "error": error }),
                };
                append(&data.join("live.log"), &entry.to_string());
            }
        }
    });
}

fn append(path: &Path, line: &str) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

fn run(shared: &Shared, data: &Path, line: &str) -> Result<serde_json::Value> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let arg = |n: usize| words.get(n).copied().ok_or(AppError::NotFound);
    let epoch = shared.epoch.load(std::sync::atomic::Ordering::SeqCst);
    // A command stands for the user at the keyboard, so the idle lock waits.
    shared.touch_activity();
    let json = |v: &dyn erased::Json| v.json();
    match words[0] {
        "create" => {
            shared.vault().create(arg(1)?)?;
            Ok(serde_json::Value::Null)
        }
        "unlock" => {
            shared.vault().unlock_passphrase(arg(1)?)?;
            worker::poke();
            Ok(serde_json::Value::Null)
        }
        "lock" => {
            shared.vault().lock();
            Ok(serde_json::Value::Null)
        }
        "turn_on" => {
            let status = commands::turn_on(shared)?;
            Ok(serde_json::json!({ "on": status.transport.on }))
        }
        "add" => {
            let mut vault = shared.vault();
            let sealer = vault.sealer()?;
            let db = vault.require_open_mut()?;
            let batch = records::Batch::begin(db, "Add")?;
            let id = batch.create("customer", row! { "name" => arg(1)? })?;
            batch.commit(None)?;
            if let Ok(ssn) = arg(2) {
                protected::save(db, &sealer, &id, protected::Field::Ssn, Some(ssn))?;
            }
            worker::poke();
            Ok(serde_json::Value::Null)
        }
        "offer" => {
            let cloud = bridge::Cloud::new()?;
            let running = worker::link().is_some_and(|l| l.on());
            let view = commands::offer_start(&shared.vault(), &cloud, running, hlc::wall_ms())?;
            // The other copy reads the code from this file, as a user would paste it.
            std::fs::write(data.join("live-pair.txt"), &view.text)?;
            Ok(serde_json::json!({ "expires_at": view.expires_at, "qr_modules": view.qr.size }))
        }
        "poll" => json(&commands::offer_poll(&bridge::Cloud::new()?, hlc::wall_ms())?),
        "confirm" => json(&commands::confirm_offer(shared, arg(1)?)?),
        "join" => {
            let text = std::fs::read_to_string(arg(1)?)?;
            let cloud = bridge::Cloud::new()?;
            let me = super::device::me();
            let hello = super::pairing::Hello { name: me.name, platform: me.platform };
            let view = commands::join_start(&shared.vault(), &cloud, &text, &hello, hlc::wall_ms())?;
            // The code the screen would show, for the operator to type on the member.
            std::fs::write(data.join("live-code.txt"), &view.code)?;
            Ok(serde_json::json!({ "expires_at": view.expires_at }))
        }
        "peek" => {
            use super::pairing::Rendezvous;
            let text = std::fs::read_to_string(arg(1)?)?;
            let cloud = bridge::Cloud::new()?;
            let [hello, seal] = super::pairing::names_of(&text)?;
            Ok(
                serde_json::json!({ "hello": cloud.get(&hello)?.is_some(), "seal": cloud.get(&seal)?.is_some() }),
            )
        }
        "join_poll" => Ok(serde_json::json!(commands::join_poll(&bridge::Cloud::new()?, hlc::wall_ms())?)),
        "finish" => {
            commands::finish_join(shared, epoch, arg(1)?)?;
            Ok(serde_json::Value::Null)
        }
        "passphrase" => {
            shared.vault().change_passphrase(arg(1)?, arg(2)?)?;
            Ok(serde_json::Value::Null)
        }
        "report" => {
            let vault = shared.vault();
            let db = vault.require_open()?;
            let customers = records::count(db, "SELECT count(*) FROM customer WHERE deleted_at IS NULL", [])?;
            let ssn_ok = match (arg(1), arg(2)) {
                (Ok(pass), Ok(expect)) => {
                    let key = vault.field_from_passphrase(pass)?;
                    let sealer = vault.sealer()?;
                    let ids: Vec<String> = {
                        let mut query =
                            db.prepare("SELECT customer_id FROM protected WHERE field = 'ssn'")?;
                        query.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
                    };
                    let expect = protected::normal(expect);
                    Some(ids.iter().any(|id| {
                        protected::open(db, &sealer, &key, id, protected::Field::Ssn)
                            .is_ok_and(|v| v.as_str() == expect.as_str())
                    }))
                }
                _ => None,
            };
            let devices = keyring::list(db)?;
            let account = vault.device_account()?;
            let ours: Option<String> =
                db.query_row("SELECT nonce FROM sync_device WHERE id = 1", [], |r| r.get(0)).ok();
            let nonce_match = bridge::nonce_get(&account).map(|kept| kept.is_some() && kept == ours);
            let transport = worker::link().map(|l| l.transport(bridge::available()));
            Ok(serde_json::json!({
                "customers": customers,
                "ssn_ok": ssn_ok,
                "device": format!("{:016x}", super::device_id(db)?),
                "devices": devices.len(),
                "nonce_match": nonce_match,
                "pending": records::count(db, "SELECT count(*) FROM sync_row WHERE dirty = 1", [])?,
                "transport": transport.map(|t| serde_json::json!({ "on": t.on, "problem": t.problem, "waiting": t.waiting, "damaged": t.damaged })),
            }))
        }
        "doc" => {
            let source = PathBuf::from(arg(1)?);
            let mut vault = shared.vault();
            let (db, store, _) = vault.workspace()?;
            let staged = store.stage(&source, &|| true)?;
            let batch = records::Batch::begin(db, "Add")?;
            records::documents::add_in(
                &batch,
                store,
                vec![(&staged, row! { "name" => arg(2)? }, true)],
                &[],
            )?;
            batch.commit(None)?;
            worker::poke();
            Ok(serde_json::json!({ "size": staged.size }))
        }
        // Each document version: where its file is, and the sha256 of its content when it is here.
        "docs" => {
            let mut vault = shared.vault();
            let keys = vault.sync_keys(super::keys::FIRST_GENERATION)?;
            let (db, store, _) = vault.workspace()?;
            let versions: Vec<(String, Vec<u8>, i64)> = {
                let mut query =
                    db.prepare("SELECT file, wrapped_key, size FROM document_version ORDER BY added_at")?;
                query
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            let folder = worker::link().map(|l| &l.folder);
            let mut out = vec![];
            for (file, wrapped, size) in versions {
                let state = super::blobs::download(folder, db, &keys, store, &file, super::blobs::POLICY)?;
                let sha = store.has(&file).then(|| {
                    use sha2::Digest;
                    let mut hash = sha2::Sha256::new();
                    store
                        .stream(&file, &wrapped, size as u64, &|| true, |b| {
                            hash.update(b);
                            Ok(())
                        })
                        .map(|()| hex::encode(hash.finalize()))
                        .ok()
                });
                out.push(serde_json::json!({ "size": size, "state": state.state, "done": state.done, "total": state.total, "sha256": sha }));
            }
            Ok(serde_json::json!(out))
        }
        "purge_docs" => {
            let mut vault = shared.vault();
            let batch = {
                let db = vault.require_open_mut()?;
                let ids: Vec<String> = {
                    let mut query = db.prepare("SELECT id FROM document WHERE deleted_at IS NULL")?;
                    query.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
                };
                let batch = records::Batch::begin(db, "Delete")?;
                for id in &ids {
                    batch.trash("document", id)?;
                }
                let id = batch.id.clone();
                batch.commit(None)?;
                id
            };
            vault.purge(vec![batch], arg(1)?)?;
            worker::poke();
            Ok(serde_json::Value::Null)
        }
        "pieces" => {
            let keys = shared.vault().sync_keys(super::keys::FIRST_GENERATION)?;
            let count = bridge::blob_count(&keys.zone_name(super::keys::Zone::Blobs));
            Ok(serde_json::json!({ "pieces": count }))
        }
        _ => Err(AppError::NotFound),
    }
}

mod erased {
    pub trait Json {
        fn json(&self) -> crate::error::Result<serde_json::Value>;
    }

    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> crate::error::Result<serde_json::Value> {
            serde_json::to_value(self).map_err(|_| crate::error::AppError::Storage)
        }
    }
}
