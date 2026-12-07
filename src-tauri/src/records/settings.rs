//! Settings kept inside the encrypted vault.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use super::{Row, only};
use crate::{
    app::{App, read, write},
    error::{Reason, Result, invalid},
    vault::attempts::now,
};

const SWITCHES: &[&str] = &["show_nura", "celebrations", "motion", "cards"];
const THEMES: &[&str] = &["system", "dusk", "daylight"];
const DEFAULT_IDLE: u64 = 5;
/// How long the vault stays open after the app goes to the background on iOS (owner decision 6), in seconds.
/// It stays on this device. iOS suspends the app after about 30 seconds, and the vault locks then anyway.
const GRACES: &[u64] = &[0, 30, 60];
const DEFAULT_GRACE: u64 = 60;
pub const CONFIRM_DAYS: u64 = 30;

/// The idle limit of the open vault. The lock timer reads it every second.
static IDLE_MINUTES: AtomicU64 = AtomicU64::new(DEFAULT_IDLE);
/// The grace period of the open vault. The lifecycle reads it when the app goes to the background.
static LOCK_GRACE: AtomicU64 = AtomicU64::new(DEFAULT_GRACE);

pub fn get(db: &Connection, name: &str) -> Result<Option<String>> {
    Ok(db.query_row("SELECT value FROM setting WHERE name = ?1", [name], |r| r.get(0)).optional()?)
}

pub fn set(db: &Connection, name: &str, value: &str) -> Result<()> {
    db.execute(
        "INSERT INTO setting VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET value = excluded.value",
        [name, value],
    )?;
    Ok(())
}

pub fn clear(db: &Connection, name: &str) -> Result<()> {
    db.execute("DELETE FROM setting WHERE name = ?1", [name])?;
    Ok(())
}

pub fn idle_limit() -> Duration {
    Duration::from_secs(IDLE_MINUTES.load(Ordering::Relaxed) * 60)
}

pub fn lock_grace() -> Duration {
    Duration::from_secs(LOCK_GRACE.load(Ordering::Relaxed))
}

fn lock_grace_seconds(db: &Connection) -> Result<u64> {
    let saved = get(db, "lock_grace")?.and_then(|v| v.parse().ok());
    Ok(saved.filter(|n| GRACES.contains(n)).unwrap_or(DEFAULT_GRACE))
}

fn idle_minutes(db: &Connection) -> Result<u64> {
    let saved = get(db, "idle_minutes")?.and_then(|v| v.parse().ok());
    Ok(saved.filter(|n| (1..=30).contains(n)).unwrap_or(DEFAULT_IDLE))
}

/// Runs when the vault opens.
pub fn load(db: &Connection) -> Result<()> {
    IDLE_MINUTES.store(idle_minutes(db)?, Ordering::Relaxed);
    LOCK_GRACE.store(lock_grace_seconds(db)?, Ordering::Relaxed);
    Ok(())
}

/// Remembers that the user just typed the right passphrase.
pub fn passphrase_confirmed(db: &Connection) -> Result<()> {
    set(db, "passphrase_confirmed", &now().to_string())
}

#[derive(Serialize, PartialEq, Debug)]
pub struct Prefs {
    pub show_nura: bool,
    pub celebrations: bool,
    pub motion: bool,
    pub cards: bool,
    pub theme: String,
    pub idle_minutes: u64,
    pub lock_grace: u64,
    pub passphrase_confirmed: Option<u64>,
    pub passphrase_due: bool,
}

pub fn prefs(db: &Connection, now: u64) -> Result<Prefs> {
    let on = |name: &str| Ok::<_, crate::error::AppError>(get(db, name)?.as_deref() != Some("0"));
    let confirmed: Option<u64> = get(db, "passphrase_confirmed")?.and_then(|v| v.parse().ok());
    let theme = get(db, "theme")?.filter(|t| THEMES.contains(&t.as_str()));
    Ok(Prefs {
        show_nura: on("show_nura")?,
        celebrations: on("celebrations")?,
        motion: on("motion")?,
        cards: on("cards")?,
        theme: theme.unwrap_or_else(|| "system".into()),
        idle_minutes: idle_minutes(db)?,
        lock_grace: lock_grace_seconds(db)?,
        passphrase_confirmed: confirmed,
        // A time in the future means the clock moved, so it proves nothing.
        passphrase_due: confirmed.is_none_or(|at| at > now || now - at >= CONFIRM_DAYS * 86_400),
    })
}

pub fn save(db: &mut Connection, patch: &Row) -> Result<()> {
    only(patch, &["show_nura", "celebrations", "motion", "cards", "theme", "idle_minutes", "lock_grace"])?;
    let tx = db.transaction()?;
    for name in SWITCHES {
        match patch.get(*name) {
            None => {}
            Some(Value::Bool(on)) => set(&tx, name, if *on { "1" } else { "0" })?,
            Some(_) => return invalid(name, Reason::Format),
        }
    }
    match patch.get("theme") {
        None => {}
        Some(Value::String(theme)) if THEMES.contains(&theme.as_str()) => set(&tx, "theme", theme)?,
        Some(_) => return invalid("theme", Reason::NotAllowed),
    }
    match patch.get("idle_minutes").map(Value::as_u64) {
        None => {}
        Some(Some(minutes)) if (1..=30).contains(&minutes) => {
            set(&tx, "idle_minutes", &minutes.to_string())?;
        }
        Some(_) => return invalid("idle_minutes", Reason::NotAllowed),
    }
    match patch.get("lock_grace").map(Value::as_u64) {
        None => {}
        Some(Some(seconds)) if GRACES.contains(&seconds) => set(&tx, "lock_grace", &seconds.to_string())?,
        Some(_) => return invalid("lock_grace", Reason::NotAllowed),
    }
    tx.commit()?;
    load(db)
}

fn show_theme(app: &tauri::AppHandle, prefs: &Prefs) {
    app.set_theme(match prefs.theme.as_str() {
        "dusk" => Some(tauri::Theme::Dark),
        "daylight" => Some(tauri::Theme::Light),
        _ => None,
    });
}

/// Also applies the theme, which can't be read while the vault is locked.
#[tauri::command]
pub async fn settings_get(app: tauri::AppHandle, shared: App<'_>) -> Result<Prefs> {
    let found = read(&shared, |db| prefs(db, now())).await?;
    show_theme(&app, &found);
    Ok(found)
}

#[tauri::command]
pub async fn settings_save(app: tauri::AppHandle, shared: App<'_>, patch: Row) -> Result<Prefs> {
    let found = write(&shared, move |db| {
        save(db, &patch)?;
        prefs(db, now())
    })
    .await?;
    show_theme(&app, &found);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{row, vault::db::memory};

    #[test]
    fn settings_have_defaults_save_and_refuse_bad_values() {
        let mut db = memory();
        let start = prefs(&db, 100).unwrap();
        assert!(start.show_nura && start.celebrations && start.motion && start.cards);
        assert_eq!((start.theme.as_str(), start.idle_minutes), ("system", 5));
        save(&mut db, &row! { "show_nura" => false, "theme" => "dusk" }).unwrap();
        let next = prefs(&db, 100).unwrap();
        assert!(!next.show_nura && next.celebrations);
        assert_eq!(next.theme, "dusk");
        for bad in [
            row! { "theme" => "neon" },
            row! { "show_nura" => "yes" },
            row! { "idle_minutes" => 0 },
            row! { "idle_minutes" => 31 },
            row! { "idle_minutes" => 1.5 },
            row! { "idle_minutes" => -1 },
            row! { "passphrase_confirmed" => 1 },
            // A refused value must not save the ones before it.
            row! { "show_nura" => true, "idle_minutes" => 99 },
        ] {
            assert!(save(&mut db, &bad).is_err(), "{bad:?}");
        }
        assert_eq!(prefs(&db, 100).unwrap(), next);
        for minutes in [1, 30] {
            save(&mut db, &row! { "idle_minutes" => minutes }).unwrap();
            assert_eq!(idle_minutes(&db).unwrap(), minutes);
        }
    }

    #[test]
    fn the_lock_grace_period_takes_only_its_choices_and_stays_on_this_device() {
        let mut db = memory();
        assert_eq!(prefs(&db, 100).unwrap().lock_grace, 60, "owner decision 6: one minute");
        for bad in [row! { "lock_grace" => 45 }, row! { "lock_grace" => -1 }, row! { "lock_grace" => "60" }] {
            assert!(save(&mut db, &bad).is_err(), "{bad:?}");
        }
        for seconds in [0, 30, 60] {
            save(&mut db, &row! { "lock_grace" => seconds }).unwrap();
            assert_eq!(lock_grace_seconds(&db).unwrap(), seconds);
            assert_eq!(prefs(&db, 100).unwrap().lock_grace, seconds);
        }
        assert!(!crate::sync::classes::table("setting").unwrap().syncs_key("lock_grace"));
    }

    #[test]
    fn passphrase_is_asked_for_after_30_days() {
        let db = memory();
        assert!(prefs(&db, 100).unwrap().passphrase_due);
        set(&db, "passphrase_confirmed", "1000").unwrap();
        let due = |at: u64| prefs(&db, at).unwrap().passphrase_due;
        assert!(!due(1000 + 30 * 86_400 - 1));
        assert!(due(1000 + 30 * 86_400));
        assert!(due(999));
    }
}
