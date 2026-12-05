//! The sync worker: the Rust half of the transport. Swift's callbacks land in `Link` and only touch the
//! `sync/` folder. The worker thread takes the vault while it is unlocked, applies the inbox, clears what
//! CloudKit saved and seals new changes into the outbox, then tells Swift and the page (spec, "Transport").
//!
//! It asks CloudKit for changes when the vault unlocks and every 60 seconds while it stays unlocked. Swift
//! also asks when the app becomes active and when a push arrives.

use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{
    apply::Applied,
    blobs,
    folder::{self, Config, Folder},
    inbox, keyring,
    keys::{SyncKeys, Zone},
    outbox,
    record::{self, ZoneHeader},
    rekey, restore,
};
use crate::{
    error::Result,
    vault::{Vault, store::Store},
};

/// How often the worker asks CloudKit for changes while the vault is unlocked.
pub const PULL_EVERY: Duration = Duration::from_secs(60);
/// How long the worker sleeps when nobody wakes it.
pub const IDLE: Duration = Duration::from_secs(5);

/// What Swift reports. These match `swift/shared/Sync.swift`.
pub mod event {
    /// A fetch finished.
    pub const FETCHED: i32 = 1;
    /// Records were saved.
    pub const SENT: i32 = 2;
    /// CloudKit failed, with its `CKError` code. Swift sends -1 for anything else.
    pub const ERROR: i32 = 3;
    /// The iCloud account status, as `CKAccountStatus`.
    pub const ACCOUNT: i32 = 4;
    /// The account signed out or changed. Every row goes again.
    pub const RESET: i32 = 5;
    /// A zone was deleted. The code says why.
    pub const ZONE_GONE: i32 = 6;
    /// Records reached the inbox.
    pub const RECEIVED: i32 = 7;
    /// `ZONE_GONE` codes. A deleted zone means a key reset on another device (`rekey`).
    pub const ZONE_DELETED: i32 = 0;
    pub const ZONE_PURGED: i32 = 1;
    pub const ZONE_RESET: i32 = 2;
    /// The blob zone alone was deleted.
    pub const ZONE_BLOB_DELETED: i32 = 3;
}

/// What the transport remembers between launches, in `sync/status.json`. Kinds of problems only.
#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq, Eq)]
#[serde(default)]
struct Saved {
    /// When a fetch or a send last worked, in seconds since 1970.
    last_sync: Option<i64>,
    /// The last thing that went wrong, as a kind: `offline`, `busy`, `full`, `setup`, `deleted`, `failed`.
    problem: Option<String>,
    /// The iCloud account, when it can't sync: `no_account`, `restricted`, `account_unavailable`.
    account: Option<String>,
    /// The `min_reader` of the zone header this device last fetched. The header comes once, so this
    /// is kept, and each build compares it with the format it reads: an update lifts the block.
    min_reader: Option<u8>,
    /// The `sync_format` of that header. A status file from before this was kept has none.
    sync_format: Option<u8>,
    /// Fetched records this vault could not open.
    damaged: u64,
    /// Rows too large to send.
    too_large: u64,
    /// Downloaded files that didn't match their record.
    damaged_files: u64,
    /// The last `CKError` code, shown handled or not, so a support question can be answered.
    last_code: Option<i32>,
    /// The recovery record in iCloud still holds an older passphrase, because writing it again failed.
    recovery_stale: bool,
}

/// What Settings shows about the transport on this device.
#[derive(Serialize, Default, Debug, Clone, PartialEq, Eq)]
pub struct Transport {
    /// This build can reach iCloud.
    pub available: bool,
    /// This device runs the transport.
    pub on: bool,
    pub last_sync: Option<i64>,
    /// The problem to show, as a kind. The page words it.
    pub problem: Option<String>,
    /// Records sealed and waiting for CloudKit.
    pub waiting: u64,
    pub too_large: u64,
    pub damaged: u64,
    /// Document file pieces waiting to go up or come down.
    pub files_up: u64,
    pub files_down: u64,
    pub damaged_files: u64,
    /// A restore is taking in iCloud's copy, and nothing goes out until it has.
    pub restoring: bool,
    /// A key reset made here: `upload` while everything goes to the new zones, `delete` while the old ones
    /// go. `None` once the old zones are gone.
    pub rekeying: Option<&'static str>,
    /// The recovery record in iCloud still holds an older passphrase.
    pub recovery_stale: bool,
}

/// The kind of problem a `CKError` code means, or `None` for codes the transport handles itself.
pub fn problem_of(code: i32) -> Option<&'static str> {
    Some(match code {
        // partialFailure, unknownItem, serverRecordChanged, operationCancelled, batchRequestFailed and
        // zoneNotFound: each failed record is handled on its own.
        2 | 11 | 14 | 20 | 22 | 26 => return None,
        // networkUnavailable, networkFailure, serverResponseLost
        3 | 4 | 34 => "offline",
        // serviceUnavailable, requestRateLimited, zoneBusy
        6 | 7 | 23 => "busy",
        9 => "no_account",
        25 => "full",
        // badContainer, missingEntitlement, permissionFailure
        5 | 8 | 10 => "setup",
        32 => "restricted",
        28 => "deleted",
        36 => "account_unavailable",
        _ => "failed",
    })
}

/// The account problem a `CKAccountStatus` means. 1 is available. 0 (could not determine) keeps what
/// was known.
fn account_of(status: i32) -> Option<Option<&'static str>> {
    match status {
        1 => Some(None),
        2 => Some(Some("restricted")),
        3 => Some(Some("no_account")),
        4 => Some(Some("account_unavailable")),
        _ => None,
    }
}

/// What one step of the worker did.
#[derive(Debug, Default)]
pub struct Stepped {
    pub applied: Applied,
    /// Records put in the outbox.
    pub queued: usize,
    /// The inbox still holds records for the next step.
    pub more: bool,
    /// A newer passphrase wrap from the keyring, for `keys.json`.
    pub wrap: Option<keyring::Wrap>,
    /// A restore finished taking in iCloud's copy in this step.
    pub restored: bool,
}

/// The transport state that Swift's callbacks and the worker share. Nothing here holds the vault.
pub struct Link {
    pub folder: Folder,
    saved: Mutex<Saved>,
    on: AtomicBool,
    resend: AtomicBool,
    /// The blob zone is new or empty: every file goes up again.
    blob_reset: AtomicBool,
    stop: AtomicBool,
    bell: (Mutex<bool>, std::sync::Condvar),
    /// The header this build writes: the format it writes and the oldest reader that may send with it.
    build: ZoneHeader,
}

impl Link {
    pub fn new(folder: Folder) -> Self {
        let saved = std::fs::read(folder.status_path())
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let on = folder.config().is_some();
        Self {
            folder,
            saved: Mutex::new(saved),
            on: AtomicBool::new(on),
            resend: AtomicBool::new(false),
            blob_reset: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            bell: (Mutex::new(false), std::sync::Condvar::new()),
            build: ZoneHeader::current(),
        }
    }

    /// Makes this link act as a build with other format numbers, for the mixed-version drill.
    #[cfg(test)]
    pub(super) fn pretend_build(&mut self, sync_format: u8, min_reader: u8) {
        self.build = ZoneHeader { sync_format, min_reader, extra: vec![] };
    }

    pub fn on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    fn update(&self, change: impl FnOnce(&mut Saved)) {
        let mut saved = self.saved.lock().unwrap_or_else(|e| e.into_inner());
        let before = saved.clone();
        change(&mut saved);
        if *saved != before
            && let Ok(text) = serde_json::to_vec(&*saved)
        {
            // The status is for display. Losing it in a crash costs only the last sync time.
            let _ =
                self.folder.create().and_then(|()| folder::write(&self.folder.status_path(), &text, false));
        }
    }

    fn saved(&self) -> Saved {
        self.saved.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Whether another device uses a sync format this build can't write.
    pub(super) fn blocked(&self) -> bool {
        let min_reader = self.saved().min_reader;
        min_reader.is_some_and(|min_reader| {
            let zone = ZoneHeader { min_reader, ..self.build.clone() };
            record::may_send_as(Some(&zone), self.build.sync_format).is_err()
        })
    }

    /// Wakes the worker now.
    pub fn wake(&self) {
        let (rung, bell) = &self.bell;
        *rung.lock().unwrap_or_else(|e| e.into_inner()) = true;
        bell.notify_all();
    }

    /// Waits until woken, or for `most`.
    pub fn wait(&self, most: Duration) {
        let (rung, bell) = &self.bell;
        let guard = rung.lock().unwrap_or_else(|e| e.into_inner());
        let (mut guard, _) =
            bell.wait_timeout_while(guard, most, |rung| !*rung).unwrap_or_else(|e| e.into_inner());
        *guard = false;
    }

    /// A fetched record, from Swift. Writes the inbox only.
    /// A copy of the same record still waiting in the outbox was sealed without this one, so it goes:
    /// sent on the newer tag that Swift saves next, it would write over this copy. The worker seals the row
    /// again after it merges.
    pub fn on_fetched(&self, name: &str, bytes: &[u8]) -> bool {
        inbox::on_fetched(&self.folder, name, bytes).is_ok() && outbox::on_fetched(&self.folder, name).is_ok()
    }

    /// A saved record, from Swift. Touches the folder only.
    pub fn on_sent(&self, name: &str, bytes: &[u8]) {
        let _ = outbox::on_sent(&self.folder, name, bytes);
    }

    /// A refused save whose server copy is in the inbox, from Swift.
    pub fn on_conflict(&self, name: &str) {
        let _ = outbox::on_conflict(&self.folder, name);
        self.wake();
    }

    /// A note about one document file piece, from Swift. Touches `sync/blobs/` only.
    pub fn on_blob(&self, kind: i32, name: &str, from: Option<&std::path::Path>) -> bool {
        let done = if kind == blobs::note::ZONE_GONE {
            self.blob_reset.store(true, Ordering::SeqCst);
            true
        } else {
            blobs::on_note(&self.folder, kind, name, from).is_ok()
        };
        self.wake();
        done
    }

    /// Anything else Swift reports. See `event`.
    pub fn on_event(&self, kind: i32, code: i32) {
        match kind {
            event::FETCHED | event::SENT => self.update(|s| {
                s.last_sync = Some(crate::vault::attempts::now() as i64);
                if s.problem.as_deref() != Some("deleted") {
                    s.problem = None;
                }
            }),
            event::ERROR => {
                self.update(|s| s.last_code = Some(code));
                if let Some(problem) = problem_of(code) {
                    self.update(|s| s.problem = Some(problem.to_owned()));
                }
            }
            event::ACCOUNT => {
                if let Some(account) = account_of(code) {
                    self.update(|s| s.account = account.map(str::to_owned));
                }
            }
            event::RESET => {
                self.resend.store(true, Ordering::SeqCst);
                self.blob_reset.store(true, Ordering::SeqCst);
            }
            // Deleted by another device that reset the keys. The worker looks for the re-key record.
            event::ZONE_GONE if code == event::ZONE_DELETED => rekey::note_gone(&self.folder, false),
            event::ZONE_GONE if code == event::ZONE_BLOB_DELETED => rekey::note_gone(&self.folder, true),
            event::ZONE_GONE if code == event::ZONE_PURGED => {
                // The user deleted Nura's iCloud data. Nothing goes up again until they turn sync on.
                let _ = self.folder.forget_config();
                self.on.store(false, Ordering::SeqCst);
                self.stop.store(true, Ordering::SeqCst);
                self.update(|s| s.problem = Some("deleted".into()));
            }
            // Reset with the iCloud account's encrypted data, which takes the blob zone too.
            event::ZONE_GONE => {
                self.resend.store(true, Ordering::SeqCst);
                self.blob_reset.store(true, Ordering::SeqCst);
            }
            // The inbox has records: the wake below is all it needs.
            event::RECEIVED => {}
            _ => {}
        }
        self.wake();
    }

    /// Stops the transport on this device, as when the user deleted Nura's iCloud data. Turning sync on
    /// again starts it.
    pub fn off(&self) {
        let _ = self.folder.forget_config();
        self.on.store(false, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
        self.wake();
    }

    /// A key reset moved this device to new zones (`rekey::switch` already reset the folder): what this
    /// link remembered belongs to the old ones.
    pub fn switched(&self) {
        *self.saved.lock().unwrap_or_else(|e| e.into_inner()) = Saved::default();
        self.resend.store(false, Ordering::SeqCst);
        self.blob_reset.store(true, Ordering::SeqCst);
        self.on.store(self.folder.config().is_some(), Ordering::SeqCst);
        self.wake();
    }

    /// The zones of this device's keys are gone and no re-key record says where they went: another device
    /// reset the keys while this one was offline. Sync stops here until the device pairs again.
    pub fn lost(&self) {
        self.off();
        self.update(|s| s.problem = Some("pair_again".into()));
    }

    /// The blob zone was deleted on its own, not by a key reset: every file goes up again into a new one.
    pub fn blob_zone_gone(&self) {
        let _ = folder::remove(&self.folder.blobs().join("token"));
        self.blob_reset.store(true, Ordering::SeqCst);
        self.wake();
    }

    /// Whether writing the recovery record again failed after a passphrase change or a key reset.
    pub fn note_recovery(&self, stale: bool) {
        self.update(|s| s.recovery_stale = stale);
    }

    /// Whether Swift asked the transport to stop, once.
    pub fn take_stop(&self) -> bool {
        self.stop.swap(false, Ordering::SeqCst)
    }

    /// What Settings shows.
    pub fn transport(&self, available: bool) -> Transport {
        let saved = self.saved();
        let problem = if self.blocked() {
            Some("update_needed".to_owned())
        } else {
            saved.account.clone().or(saved.problem.clone())
        };
        Transport {
            available,
            on: self.on(),
            last_sync: saved.last_sync,
            problem,
            waiting: Folder::names(&self.folder.outbox()).len() as u64,
            too_large: saved.too_large,
            damaged: saved.damaged,
            files_up: Folder::names(&self.folder.blobs().join(blobs::Part::Out.dir())).len() as u64,
            files_down: Folder::names(&self.folder.blobs().join(blobs::Part::Want.dir())).len() as u64,
            damaged_files: saved.damaged_files,
            restoring: self.on() && restore::pending(&self.folder),
            rekeying: rekey::plan(&self.folder).and_then(|p| match p.stage {
                rekey::Stage::Upload => Some("upload"),
                rekey::Stage::Delete => Some("delete"),
                rekey::Stage::Done => None,
            }),
            recovery_stale: saved.recovery_stale,
        }
    }

    /// Turns the transport on for this device: sync on in the vault (every row stamped for the first
    /// upload), the zone names in `sync/config.json`, and the zone header in the outbox. When the vault
    /// already had sync on, every row goes again.
    pub fn turn_on(&self, db: &mut Connection, keys: &SyncKeys) -> Result<Config> {
        if super::enabled(db)? {
            outbox::resend_all(&self.folder, db)?;
        } else {
            super::fresh_device(db)?;
            super::enable(db)?;
        }
        let config = Config { data_zone: keys.zone_name(Zone::Data), blob_zone: keys.zone_name(Zone::Blobs) };
        self.folder.save_config(&config)?;
        let header = record::seal_header(keys, &self.build)?;
        outbox::put(&self.folder, &header.name, &header.bytes)?;
        self.update(|s| {
            s.problem = None;
            // The header this device just queued. Over a header already in the zone the save conflicts,
            // and the copy that comes back through the inbox replaces these.
            s.min_reader = Some(self.build.min_reader);
            s.sync_format = Some(self.build.sync_format);
        });
        self.on.store(true, Ordering::SeqCst);
        Ok(config)
    }

    /// One pass over the unlocked vault: answers from CloudKit, then the inbox, then new changes into the
    /// outbox. `first` is the first pass since the vault unlocked.
    pub fn step(&self, db: &mut Connection, keys: &SyncKeys, first: bool) -> Result<Stepped> {
        let mut out = Stepped::default();
        if !self.on() {
            return Ok(out);
        }
        // A vault that a restore swapped in takes in iCloud's copy before anything goes out (`restore`).
        if restore::begin(&self.folder, db, keys)? == restore::Begun::Other {
            // It is another vault, with zones of its own. Sync stops here until the user turns it on for it.
            self.off();
            self.update(|s| s.problem = Some("other_vault".into()));
            return Ok(out);
        }
        if !super::enabled(db)? {
            return Ok(out);
        }
        let restoring = restore::active(db)?;
        if self.resend.swap(false, Ordering::SeqCst) {
            // The data zone is new or empty, so the blob zone may be too. Pieces already there are found
            // there again and not sent twice.
            self.blob_reset.store(true, Ordering::SeqCst);
            outbox::resend_all(&self.folder, db)?;
            // A new or emptied zone needs the header too. Over a header already there, the save conflicts
            // and this copy is dropped.
            self.put_header(keys)?;
        }
        if first {
            outbox::check(&self.folder, db)?;
        }
        outbox::settle(&self.folder, db)?;
        // Receipts name the device a change came from, when the keyring lists it.
        let devices = keyring::devices(db).unwrap_or_default();
        let drained = inbox::drain(&self.folder, db, keys, &devices, restoring.as_ref())?;
        out.applied = drained.applied;
        out.more = drained.more;
        if let Some(theirs) = &drained.keyring {
            out.wrap = keyring::receive(db, theirs)?;
        }
        if let Some(header) = &drained.header {
            self.update(|s| {
                s.min_reader = Some(header.min_reader);
                s.sync_format = Some(header.sync_format);
            });
            self.raise_header(keys, header)?;
        } else if first {
            // An updated build: the header came once, long before. What this device saw of it is enough
            // unless a newer build wrote it, whose keys only the fetched copy holds.
            let saved = self.saved();
            if let Some(min_reader) = saved.min_reader {
                let sync_format = saved.sync_format.unwrap_or(min_reader);
                if sync_format <= self.build.sync_format {
                    self.raise_header(keys, &ZoneHeader { sync_format, min_reader, extra: vec![] })?;
                }
            }
        }
        if drained.damaged > 0 {
            self.update(|s| s.damaged += drained.damaged as u64);
        }
        if restoring.is_some() {
            if !restore::finish(&self.folder, db)? {
                return Ok(out);
            }
            out.restored = true;
            // Files the restored vault lists are checked against the blob zone, and missing pieces go up.
            self.blob_reset.store(true, Ordering::SeqCst);
            self.put_header(keys)?;
        }
        if self.blocked() {
            outbox::hold(&self.folder, db)?;
            return Ok(out);
        }
        let flushed = outbox::flush(&self.folder, db, keys)?;
        out.queued = flushed.queued + usize::from(keyring::flush(&self.folder, db, keys)?);
        self.update(|s| s.too_large = flushed.too_large.len() as u64);
        // A key reset made here retires the old zones once everything is in the new ones.
        if rekey::plan(&self.folder).is_some_and(|p| p.stage == rekey::Stage::Upload)
            && rekey::uploaded(&self.folder, db, out.queued)?
        {
            rekey::note_uploaded(&self.folder)?;
        }
        Ok(out)
    }

    /// Puts the zone header back, for a new or emptied zone: this build's numbers, or the higher ones this
    /// device last saw there. A build that may not send puts nothing, so it can't lower the zone's header.
    fn put_header(&self, keys: &SyncKeys) -> Result<()> {
        if self.blocked() {
            return Ok(());
        }
        let saved = self.saved();
        let header = ZoneHeader {
            sync_format: self.build.sync_format.max(saved.sync_format.unwrap_or(0)),
            min_reader: self.build.min_reader.max(saved.min_reader.unwrap_or(0)),
            extra: vec![],
        };
        let sealed = record::seal_header(keys, &header)?;
        outbox::put(&self.folder, &sealed.name, &sealed.bytes)?;
        self.update(|s| {
            s.min_reader = Some(header.min_reader);
            s.sync_format = Some(header.sync_format);
        });
        Ok(())
    }

    /// Puts a raised zone header in the outbox when this build writes a newer format or needs a newer reader
    /// than `zone` says (spec, "Schema changes"). A save over a newer copy conflicts, the copy comes back
    /// through the inbox, and the next step raises that one.
    fn raise_header(&self, keys: &SyncKeys, zone: &ZoneHeader) -> Result<()> {
        let Some(up) = zone.raised(&self.build) else { return Ok(()) };
        let sealed = record::seal_header(keys, &up)?;
        outbox::put(&self.folder, &sealed.name, &sealed.bytes)?;
        self.update(|s| {
            s.min_reader = Some(up.min_reader);
            s.sync_format = Some(up.sync_format);
        });
        Ok(())
    }

    /// One pass over document files (`blobs::step`), after `step`.
    pub fn blobs(
        &self,
        db: &Connection,
        store: &Store,
        keys: &SyncKeys,
        policy: blobs::Policy,
        alive: crate::vault::store::Alive,
    ) -> Result<blobs::Stepped> {
        if !self.on() || !super::enabled(db)? || restore::pending(&self.folder) {
            return Ok(blobs::Stepped::default());
        }
        let reset = self.blob_reset.swap(false, Ordering::SeqCst);
        let stepped = blobs::step(&self.folder, db, store, keys, policy, reset, blobs::Mode::Full, alive);
        if stepped.is_err() && reset {
            self.blob_reset.store(true, Ordering::SeqCst);
        }
        let stepped = stepped?;
        if stepped.damaged > 0 {
            self.update(|s| s.damaged_files += stepped.damaged as u64);
        }
        Ok(stepped)
    }

    /// Seals what is dirty into the outbox, so it can go while the vault is locked.
    pub fn flush(&self, db: &Connection, keys: &SyncKeys) -> Result<usize> {
        if !self.on() || !super::enabled(db)? || self.blocked() || restore::pending(&self.folder) {
            return Ok(0);
        }
        let rows = outbox::flush(&self.folder, db, keys)?.queued;
        Ok(rows + usize::from(keyring::flush(&self.folder, db, keys)?))
    }
}

static LINK: OnceLock<Arc<Link>> = OnceLock::new();

/// The app's link, once the transport started.
pub fn link() -> Option<&'static Arc<Link>> {
    LINK.get()
}

/// Sets the app's link. Only the app's setup calls this.
pub fn install(link: Arc<Link>) -> &'static Arc<Link> {
    LINK.get_or_init(|| link)
}

/// Tells the worker that the vault changed.
pub fn poke() {
    if let Some(link) = LINK.get() {
        link.wake();
    }
}

/// Seals pending changes before the vault locks, so CloudKit can send them while it stays locked.
pub fn before_lock(vault: &Vault) {
    let Some(link) = LINK.get() else { return };
    if !link.on() {
        return;
    }
    if let (Ok(keys), Ok(db), Ok(store)) = (vault.current_sync_keys(), vault.require_open(), vault.files()) {
        // New document files are measured and their pieces queued first, so their records can go too.
        let files = match super::enabled(db) {
            Ok(true) if !restore::pending(&link.folder) => {
                blobs::step(&link.folder, db, store, &keys, blobs::POLICY, false, blobs::Mode::Lock, &|| true)
            }
            _ => Ok(blobs::Stepped::default()),
        };
        let sealed = link.flush(db, &keys);
        if sealed.is_ok_and(|n| n > 0) || files.is_ok_and(|f| f.asked) {
            super::bridge::queue();
        }
    }
}

/// Runs the worker thread for the app.
pub fn run(link: &'static Arc<Link>, shared: Arc<crate::app::Shared>, changed: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let mut was_open = false;
        let mut pulled = std::time::Instant::now();
        loop {
            link.wait(IDLE);
            if link.take_stop() {
                super::bridge::stop();
            }
            // Rendezvous records of pairings that ended, once their code expired.
            let now = super::hlc::wall_ms();
            if super::pairing::tidy_due(now)
                && let Ok(cloud) = super::bridge::Cloud::new()
            {
                super::pairing::tidy(&cloud, now);
            }
            if !link.on() {
                was_open = false;
                continue;
            }
            // A key reset: retire the old zones of one made here, or follow one made elsewhere.
            if rekey::due(&link.folder, now)
                && let Ok(cloud) = super::bridge::Cloud::keys()
            {
                let passed = rekey::pass(&mut shared.vault(), link, &cloud, now);
                if let Ok(passed) = passed {
                    if let Some(config) = &passed.followed {
                        let _ = super::bridge::start(&link.folder, config);
                        changed();
                    }
                    if passed.lost {
                        changed();
                    }
                }
                if !link.on() {
                    continue;
                }
            }
            let epoch = shared.epoch.load(Ordering::SeqCst);
            let alive = || shared.epoch.load(Ordering::SeqCst) == epoch;
            let (stepped, files) = {
                let mut vault = shared.vault();
                let keys = vault.current_sync_keys();
                let (stepped, files) = match (keys, vault.workspace()) {
                    (Ok(keys), Ok((db, store, _))) => {
                        let stepped = link.step(db, &keys, !was_open);
                        // A purge from another device removes its files now, not at the next unlock.
                        if stepped.as_ref().is_ok_and(|s| s.applied.purged > 0) {
                            let _ = store.finish_purges(db);
                        }
                        let files = link.blobs(db, store, &keys, blobs::POLICY, &alive);
                        (Some(stepped), Some(files))
                    }
                    _ => (None, None),
                };
                // Another device changed the passphrase: the next unlock here takes the new one.
                if let Some(Ok(Stepped { wrap: Some(wrap), .. })) = &stepped {
                    let _ = vault.adopt_wrap(&wrap.value);
                }
                (stepped, files)
            };
            match files {
                Some(Ok(files)) => {
                    if files.asked {
                        super::bridge::blobs();
                    }
                    if files.received > 0 {
                        changed();
                    }
                    if files.more {
                        link.wake();
                    }
                }
                Some(Err(_)) => link.update(|s| s.problem = Some("failed".into())),
                None => {}
            }
            let Some(stepped) = stepped else {
                was_open = false;
                continue;
            };
            if !was_open || pulled.elapsed() >= PULL_EVERY {
                super::bridge::now();
                pulled = std::time::Instant::now();
            }
            was_open = true;
            match stepped {
                Ok(stepped) => {
                    if stepped.queued > 0 {
                        super::bridge::queue();
                    }
                    if stepped.restored || stepped.applied.changed + stepped.applied.purged > 0 {
                        changed();
                    }
                    if stepped.more {
                        link.wake();
                    }
                }
                Err(_) => link.update(|s| s.problem = Some("failed".into())),
            }
        }
    });
}
