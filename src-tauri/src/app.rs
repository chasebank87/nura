//! Shared app state and the helpers every command uses.

use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use chrono::NaiveDate;
use rusqlite::Connection;
use tauri::State;

use crate::{
    error::{AppError, Result},
    records,
    vault::Vault,
};

pub struct Shared {
    pub vault: Mutex<Vault>,
    pub activity: Mutex<Instant>,
    /// Raised at every lock request, so an unlock that was already running is undone.
    pub epoch: AtomicU64,
    pub window: AtomicU64,
}

impl Shared {
    pub fn vault(&self) -> MutexGuard<'_, Vault> {
        self.vault.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn touch_activity(&self) {
        *self.activity.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    /// Undoes an unlock if a lock was requested while it ran.
    pub fn keep_open(&self, vault: &mut Vault, epoch: u64) -> Result<()> {
        if self.epoch.load(Ordering::SeqCst) == epoch {
            self.touch_activity();
            if let Ok(db) = vault.require_open() {
                crate::reminders::sync(db, true);
            }
            return Ok(());
        }
        vault.lock();
        Err(AppError::Locked)
    }

    pub fn remember_stale<T>(&self, result: Result<T>) -> Result<T> {
        if matches!(result, Err(AppError::TouchInvalidated)) {
            let _ = self.vault().mark_touch_stale();
        }
        result
    }

    /// Applies date rules once the local day changes while the vault stays open. An unlock applies them itself.
    /// This is not something the user did, so it never counts as activity.
    pub fn follow_day(&self, seen: &mut NaiveDate, today: NaiveDate) {
        if *seen == today {
            return;
        }
        let mut vault = self.vault();
        if let Ok(db) = vault.require_open_mut() {
            let done = records::policies::end_passed(db).and_then(|()| records::customers::evaluate_all(db));
            if done.is_err() {
                // The next check tries again.
                return;
            }
            crate::reminders::sync(db, false);
        }
        *seen = today;
    }

    pub fn idle(&self) -> Duration {
        self.activity.lock().unwrap_or_else(|e| e.into_inner()).elapsed()
    }
}

/// A long job the user started. Idle lock waits for it, but no longer than 2 hours.
/// The page must show progress only while one runs.
pub struct LongWork(Instant);

static LONG: Mutex<Vec<Instant>> = Mutex::new(vec![]);
const LONG_LIMIT: Duration = Duration::from_secs(2 * 3600);

impl LongWork {
    pub fn begin() -> Self {
        let start = Instant::now();
        LONG.lock().unwrap_or_else(|e| e.into_inner()).push(start);
        Self(start)
    }

    pub fn holds_idle_lock() -> bool {
        LONG.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|start| start.elapsed() < LONG_LIMIT)
    }
}

impl Drop for LongWork {
    fn drop(&mut self) {
        let mut all = LONG.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = all.iter().position(|start| *start == self.0) {
            all.remove(at);
        }
    }
}

pub type App<'a> = State<'a, Arc<Shared>>;
/// Runs slow key work away from the interface thread.
///
/// `work` gets the lock epoch from when the user asked, so a lock request during the wait counts.
pub async fn blocking<T: Send + 'static>(
    shared: &App<'_>,
    work: impl FnOnce(&Shared, u64) -> Result<T> + Send + 'static,
) -> Result<T> {
    let shared = Arc::clone(shared);
    let epoch = shared.epoch.load(Ordering::SeqCst);
    shared.touch_activity();
    tauri::async_runtime::spawn_blocking(move || work(&shared, epoch)).await.map_err(|_| AppError::Storage)?
}

/// Runs a read against the open vault. Fails with `Locked` otherwise.
pub async fn read<T: Send + 'static>(
    shared: &App<'_>,
    work: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
) -> Result<T> {
    blocking(shared, move |s, _| work(s.vault().require_open()?)).await
}

/// Runs a change against the open vault. Use `records::Batch` inside so it can be undone.
pub async fn write<T: Send + 'static>(
    shared: &App<'_>,
    work: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
) -> Result<T> {
    write_in(shared, move |db, _| work(db)).await
}

/// `write`, with the app folder that holds the vault, for work that also reads a file beside it.
pub async fn write_in<T: Send + 'static>(
    shared: &App<'_>,
    work: impl FnOnce(&mut Connection, &std::path::Path) -> Result<T> + Send + 'static,
) -> Result<T> {
    blocking(shared, move |s, _| {
        let mut vault = s.vault();
        let root = vault.root().to_path_buf();
        let db = vault.require_open_mut()?;
        let out = work(db, &root)?;
        crate::reminders::sync(db, false);
        // The worker seals the change for iCloud, if sync is on.
        crate::sync::worker::poke();
        Ok(out)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_work_holds_the_idle_lock_for_two_hours_at_most() {
        assert!(!LongWork::holds_idle_lock());
        let work = LongWork::begin();
        assert!(LongWork::holds_idle_lock());
        drop(work);
        assert!(!LongWork::holds_idle_lock());
        if let Some(old) = Instant::now().checked_sub(LONG_LIMIT) {
            LONG.lock().unwrap().push(old);
            assert!(!LongWork::holds_idle_lock());
        }
    }

    #[test]
    fn a_new_local_day_applies_date_rules_and_is_not_activity() {
        use crate::{records::*, row};
        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::new(dir.path().to_owned()).unwrap();
        vault.create("orchard teacup sunday").unwrap();
        let now = today();
        let past = |n: u64| (now - chrono::Days::new(n)).to_string();
        let db = vault.require_open_mut().unwrap();
        let customer = customers::save(db, None, row! { "name" => "Ann" }, None, None).unwrap().id.unwrap();
        let batch = Batch::begin(db, "Add").unwrap();
        let policy = batch
            .create(
                "policy",
                row! {
                    "customer_id" => customer, "plan_name" => "P", "plan_type" => "T", "carrier" => "C",
                    "status" => "active", "ever_active" => 1, "effective_date" => past(30),
                },
            )
            .unwrap();
        customers::evaluate_status(&batch, &customer, None).unwrap();
        batch.commit(None).unwrap();
        // The state this vault would have just after midnight.
        db.execute("UPDATE policy SET end_date = ?1", [past(1)]).unwrap();
        let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(100)) else { return };
        let shared = Shared {
            vault: Mutex::new(vault),
            activity: Mutex::new(long_ago),
            epoch: AtomicU64::new(0),
            window: AtomicU64::new(0),
        };
        let state = |shared: &Shared| {
            let vault = shared.vault();
            let db = vault.require_open().unwrap();
            let of = |table, id| live(db, table, id).unwrap()["status"].as_str().unwrap().to_owned();
            (of("policy", &policy), of("customer", &customer))
        };
        let mut seen = now;
        shared.follow_day(&mut seen, now);
        assert_eq!(state(&shared), ("active".into(), "client".into()), "the day did not change");
        seen = now - chrono::Days::new(1);
        shared.follow_day(&mut seen, now);
        assert_eq!(state(&shared), ("ended".into(), "inactive".into()));
        assert_eq!(seen, now);
        assert!(shared.idle() >= Duration::from_secs(100), "the idle timer kept running");
        // While locked nothing is read, and the unlock does the work.
        shared.vault().lock();
        seen = now - chrono::Days::new(1);
        shared.follow_day(&mut seen, now);
        assert_eq!(seen, now);
        assert!(shared.vault().require_open().is_err());
    }
}
