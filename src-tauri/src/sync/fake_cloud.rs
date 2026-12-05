//! An in-memory stand-in for the CloudKit private database, and replicas that sync through it. Every sync
//! test uses these until the real transport exists (ticket 09).
//!
//! The cloud holds sealed bytes only, by zone and record name. Each save gets a new server change tag from
//! one counter, which also orders changes: a change token is the highest tag a replica has seen. A save
//! that names an older tag than the server holds is refused with the server's copy, as CloudKit's
//! `serverRecordChanged` is.
//!
//! The network between a replica and the cloud can fail the way ticket 08's suite needs: `push_with` drops
//! a save, loses its answer, or crashes the device after the save, and `pull_with` delays part of a fetch,
//! reorders and repeats records, loses the fetch, or crashes the device before or during the apply. A
//! crash keeps what the vault committed and forgets the rest (`restart`).

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use chrono::NaiveDate;
use rusqlite::Connection;

use super::{
    apply::{Applied, Devices, apply_at, crash},
    hlc,
    keys::{SyncKeys, Zone},
    record::{self, Record},
};
use crate::{error::Result, vault::crypto::Key};

/// One stored record: its sealed bytes and its server change tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub bytes: Vec<u8>,
    pub tag: u64,
}

/// The result of a save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// Stored under this new tag.
    Done(u64),
    /// The server holds a newer copy than the one the save was based on.
    Conflict(Stored),
}

#[derive(Default)]
struct State {
    zones: BTreeMap<String, BTreeMap<String, Stored>>,
    /// Deleted record names by zone, with the tag of the deletion.
    deleted: BTreeMap<String, BTreeMap<String, u64>>,
    /// Zones deleted whole, as a key reset deletes the old generation's.
    gone: std::collections::BTreeSet<String>,
    last: u64,
}

/// A shared cloud. Clones see the same records.
#[derive(Clone, Default)]
pub struct FakeCloud {
    state: Arc<Mutex<State>>,
}

impl FakeCloud {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Saves `bytes` as a change to the copy with tag `base`, or as a new record when `base` is `None`.
    pub fn save(&self, zone: &str, name: &str, bytes: Vec<u8>, base: Option<u64>) -> Saved {
        let mut state = self.state();
        if let Some(current) = state.zones.get(zone).and_then(|z| z.get(name))
            && base != Some(current.tag)
        {
            return Saved::Conflict(current.clone());
        }
        state.last += 1;
        let tag = state.last;
        state.zones.entry(zone.to_owned()).or_default().insert(name.to_owned(), Stored { bytes, tag });
        if let Some(deleted) = state.deleted.get_mut(zone) {
            deleted.remove(name);
        }
        Saved::Done(tag)
    }

    /// Deletes a record, as `modifyRecords(deleting:)` does. False when it wasn't there.
    pub fn delete(&self, zone: &str, name: &str) -> bool {
        let mut state = self.state();
        if state.zones.get_mut(zone).and_then(|z| z.remove(name)).is_none() {
            return false;
        }
        state.last += 1;
        let tag = state.last;
        state.deleted.entry(zone.to_owned()).or_default().insert(name.to_owned(), tag);
        true
    }

    /// Deletes a whole zone, as `modifyRecordZones(deleting:)` does. Devices that read it before find it
    /// gone (`zone_gone`); nothing in this stand-in makes it again.
    pub fn delete_zone(&self, zone: &str) {
        let mut state = self.state();
        state.zones.remove(zone);
        state.deleted.remove(zone);
        state.gone.insert(zone.to_owned());
    }

    /// Whether a zone was deleted whole.
    pub fn zone_gone(&self, zone: &str) -> bool {
        self.state().gone.contains(zone)
    }

    /// Whether a zone is there: something was saved in it and it wasn't deleted since.
    pub fn zone_exists(&self, zone: &str) -> bool {
        let state = self.state();
        !state.gone.contains(zone) && state.zones.contains_key(zone)
    }

    /// The names deleted from `zone` after `token`.
    pub fn deletions_since(&self, zone: &str, token: u64) -> Vec<String> {
        let state = self.state();
        state
            .deleted
            .get(zone)
            .map(|d| d.iter().filter(|(_, tag)| **tag > token).map(|(n, _)| n.clone()).collect())
            .unwrap_or_default()
    }

    /// Every record name a zone holds.
    pub fn names(&self, zone: &str) -> Vec<String> {
        self.state().zones.get(zone).map(|z| z.keys().cloned().collect()).unwrap_or_default()
    }

    /// Every record in `zone` changed after `token`, oldest change first, and the token to use next.
    pub fn changes_since(&self, zone: &str, token: u64) -> (Vec<(String, Stored)>, u64) {
        let state = self.state();
        let mut found: Vec<(String, Stored)> = state
            .zones
            .get(zone)
            .map(|z| z.iter().filter(|(_, s)| s.tag > token).map(|(n, s)| (n.clone(), s.clone())).collect())
            .unwrap_or_default();
        found.sort_by_key(|(_, s)| s.tag);
        (found, state.last.max(token))
    }

    /// The stored copy of one record.
    pub fn get(&self, zone: &str, name: &str) -> Option<Stored> {
        self.state().zones.get(zone).and_then(|z| z.get(name)).cloned()
    }

    /// How many records a zone holds.
    pub fn len(&self, zone: &str) -> usize {
        self.state().zones.get(zone).map_or(0, BTreeMap::len)
    }
}

/// What the network does with one save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// Saved, and the device hears back.
    Deliver,
    /// Lost on the way: nothing is saved, and the row waits for a later push.
    Drop,
    /// Saved, but the answer is lost. The row stays dirty and the device doesn't learn the new tag.
    LoseAck,
    /// Saved, then the device dies before it marks the row sent.
    Crash,
}

/// How one fetch goes wrong, if it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fail {
    #[default]
    None,
    /// The fetch fails. Nothing changes, and the next fetch starts from the same token.
    Lost,
    /// The device dies after the records arrive and before it applies them.
    BeforeApply,
    /// The device dies inside the apply, after this many of its commit points.
    InApply(usize),
}

/// How the records of one fetch arrive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Delivery {
    /// Only this share (out of 255) of the changes waiting on the server arrives now, oldest first. The
    /// rest come with a later fetch. `None` delivers everything.
    pub share: Option<u8>,
    /// Shuffles the records before they apply. 0 keeps the server's order.
    pub shuffle: u64,
    /// Every `repeat`-th record arrives twice. 0 repeats none.
    pub repeat: usize,
    pub fail: Fail,
}

/// Whether a push or a pull ran to the end, or the device crashed and restarted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The fetch was lost. Nothing changed.
    Lost,
    Crashed,
}

/// A tiny deterministic shuffle, for test delivery order only.
fn shuffle<T>(items: &mut [T], seed: u64) {
    if seed == 0 {
        return;
    }
    let mut state = seed;
    for at in (1..items.len()).rev() {
        // xorshift64
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let other = usize::try_from(state % (at as u64 + 1)).unwrap_or(0);
        items.swap(at, other);
    }
}

/// The vault identity that every replica of one vault shares.
pub fn shared_keys() -> (Key, String) {
    (Key::random(), uuid::Uuid::new_v4().to_string())
}

/// One device: its own in-memory vault with sync on, and what it knows about the cloud.
pub struct Replica {
    pub db: Connection,
    pub name: String,
    pub keys: SyncKeys,
    pub cloud: FakeCloud,
    /// The highest change tag fetched so far.
    pub token: u64,
    /// The server tag of each record as last seen, which a save is based on.
    pub tags: BTreeMap<String, u64>,
    pub devices: Devices,
    /// This device's local date, for the status rule after an apply.
    pub day: NaiveDate,
    /// The token and tags as the device last saved them to disk. A crash goes back to these.
    saved_token: u64,
    saved_tags: BTreeMap<String, u64>,
}

impl Replica {
    pub fn new(name: &str, cloud: &FakeCloud, identity: &(Key, String)) -> Self {
        let mut db = crate::vault::db::memory();
        super::enable(&mut db).unwrap_or_else(|e| panic!("enable sync: {e:?}"));
        let keys = SyncKeys::derive(&identity.0, &identity.1, 1);
        let mut devices = Devices::new();
        devices.insert(super::device_id(&db).unwrap_or_else(|e| panic!("device id: {e:?}")), name.to_owned());
        Self {
            db,
            name: name.to_owned(),
            keys,
            cloud: cloud.clone(),
            token: 0,
            tags: BTreeMap::new(),
            devices,
            day: crate::records::today(),
            saved_token: 0,
            saved_tags: BTreeMap::new(),
        }
    }

    /// A crash and a fresh start: what the vault committed stays, the token and tags go back to what was
    /// saved, the clock starts again from the vault, and the unlock rules run as an unlock runs them.
    pub fn restart(&mut self) -> Result<()> {
        self.token = self.saved_token;
        self.tags = self.saved_tags.clone();
        super::attach(&self.db)?;
        crate::records::forget_images(&self.db)?;
        crate::records::policies::end_passed_on(&mut self.db, self.day)?;
        crate::records::customers::evaluate_all_on(&mut self.db, self.day)?;
        Ok(())
    }

    pub fn device(&self) -> u64 {
        super::device_id(&self.db).unwrap_or_else(|e| panic!("device id: {e:?}"))
    }

    /// Learns the names of other devices, as pairing will (ticket 10).
    pub fn meet(&mut self, others: &[&Replica]) {
        for other in others {
            self.devices.insert(other.device(), other.name.clone());
        }
    }

    fn zone(&self) -> String {
        self.keys.zone_name(Zone::Data)
    }

    /// Applies records as fetched, with this device's clock and date.
    pub fn apply(&mut self, records: Vec<Record>) -> Result<Applied> {
        apply_at(&mut self.db, records, &self.devices, hlc::wall_ms(), self.day)
    }

    /// The record of one row as this device would send it.
    pub fn record(&self, table: &str, row_id: &str) -> Option<Record> {
        Record::read(&self.db, table, row_id).unwrap_or_else(|e| panic!("read {table}: {e:?}"))
    }

    /// Sends every dirty row. A conflict merges the server's copy first and sends again. Returns how many
    /// records were saved.
    pub fn push(&mut self) -> Result<usize> {
        let mut sent = 0;
        self.push_with(|_| Fate::Deliver, &mut sent)?;
        Ok(sent)
    }

    /// Sends every dirty row, with `fate` deciding what happens to the n-th save. `sent` counts the saves
    /// the device heard back about.
    pub fn push_with(&mut self, mut fate: impl FnMut(usize) -> Fate, sent: &mut usize) -> Result<Outcome> {
        let zone = self.zone();
        let mut attempt = 0;
        for (table, row_id) in super::dirty(&self.db)? {
            loop {
                let clocks: String = self.db.query_row(
                    "SELECT clocks FROM sync_row WHERE tbl = ?1 AND row_id = ?2",
                    [&table, &row_id],
                    |r| r.get(0),
                )?;
                let Some(record) = Record::read(&self.db, &table, &row_id)? else { break };
                let sealed = record::seal(&self.keys, &record)?;
                let what = fate(attempt);
                attempt += 1;
                if what == Fate::Drop {
                    break;
                }
                let saved =
                    self.cloud.save(&zone, &sealed.name, sealed.bytes, self.tags.get(&sealed.name).copied());
                match what {
                    Fate::LoseAck => break,
                    Fate::Crash => {
                        self.restart()?;
                        return Ok(Outcome::Crashed);
                    }
                    Fate::Deliver | Fate::Drop => {}
                }
                match saved {
                    Saved::Done(tag) => {
                        self.tags.insert(sealed.name.clone(), tag);
                        self.saved_tags.insert(sealed.name, tag);
                        super::mark_sent(&self.db, &table, &row_id, &clocks)?;
                        *sent += 1;
                        break;
                    }
                    Saved::Conflict(server) => {
                        let theirs = record::open(&self.keys, &zone, &sealed.name, &server.bytes)?;
                        self.tags.insert(sealed.name, server.tag);
                        self.apply(vec![theirs])?;
                    }
                }
            }
        }
        Ok(Outcome::Done)
    }

    /// Fetches and applies every change since the last fetch.
    pub fn pull(&mut self) -> Result<Applied> {
        let mut applied = Applied::default();
        self.pull_with(Delivery::default(), &mut applied)?;
        Ok(applied)
    }

    /// Fetches and applies changes since the last fetch, delivered as `how` says. The token and tags are
    /// saved only after the apply, so a crash before then fetches the same changes again.
    pub fn pull_with(&mut self, how: Delivery, applied: &mut Applied) -> Result<Outcome> {
        if how.fail == Fail::Lost {
            return Ok(Outcome::Lost);
        }
        let zone = self.zone();
        let (mut changes, last) = self.cloud.changes_since(&zone, self.token);
        let token = match how.share {
            Some(share) if last > self.token => {
                let cut = self.token + ((last - self.token) * u64::from(share)).div_ceil(255);
                changes.retain(|(_, stored)| stored.tag <= cut);
                cut
            }
            _ => last,
        };
        let mut records = vec![];
        for (name, stored) in changes {
            self.tags.insert(name.clone(), stored.tag);
            records.push(record::open(&self.keys, &zone, &name, &stored.bytes)?);
        }
        if how.repeat > 0 {
            let again: Vec<Record> = records.iter().step_by(how.repeat).cloned().collect();
            records.extend(again);
        }
        shuffle(&mut records, how.shuffle);
        let result = match how.fail {
            Fail::BeforeApply => {
                self.restart()?;
                return Ok(Outcome::Crashed);
            }
            Fail::InApply(commits) => {
                crash::arm(Some(commits));
                let result = self.apply(records);
                let fired = crash::fired();
                crash::arm(None);
                if fired {
                    self.restart()?;
                    return Ok(Outcome::Crashed);
                }
                result
            }
            Fail::None | Fail::Lost => self.apply(records),
        };
        *applied = result?;
        self.token = token;
        self.saved_token = token;
        self.saved_tags = self.tags.clone();
        Ok(Outcome::Done)
    }

    /// Fetches, then sends.
    pub fn sync(&mut self) -> Result<(Applied, usize)> {
        let applied = self.pull()?;
        let sent = self.push()?;
        Ok((applied, sent))
    }
}

/// Syncs the replicas in turn until a whole round sends nothing.
pub fn settle(replicas: &mut [&mut Replica]) {
    for _ in 0..10 {
        let mut sent = 0;
        for replica in replicas.iter_mut() {
            let name = replica.name.clone();
            sent += replica.sync().unwrap_or_else(|e| panic!("{name} sync: {e:?}")).1;
        }
        if sent == 0 {
            // Everyone has fetched everything the last round sent.
            for replica in replicas.iter_mut() {
                let name = replica.name.clone();
                replica.pull().unwrap_or_else(|e| panic!("{name} pull: {e:?}"));
            }
            return;
        }
    }
    panic!("the replicas did not settle in 10 rounds");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_on_a_stale_tag_is_refused_with_the_server_copy_and_changes_come_in_order() {
        let cloud = FakeCloud::new();
        let first = match cloud.save("z", "a", vec![1], None) {
            Saved::Done(tag) => tag,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            cloud.save("z", "a", vec![2], None),
            Saved::Conflict(Stored { bytes: vec![1], tag: first })
        );
        let second = match cloud.save("z", "a", vec![2], Some(first)) {
            Saved::Done(tag) => tag,
            other => panic!("{other:?}"),
        };
        assert!(second > first);
        assert_eq!(
            cloud.save("z", "a", vec![3], Some(first)),
            Saved::Conflict(Stored { bytes: vec![2], tag: second })
        );
        let third = match cloud.save("z", "b", vec![9], None) {
            Saved::Done(tag) => tag,
            other => panic!("{other:?}"),
        };
        cloud.save("other", "c", vec![0], None);
        let (all, token) = cloud.changes_since("z", 0);
        assert_eq!(
            all.iter().map(|(n, s)| (n.as_str(), s.tag)).collect::<Vec<_>>(),
            [("a", second), ("b", third)]
        );
        assert!(token > third, "the token moves past changes in other zones too");
        let (since, again) = cloud.changes_since("z", second);
        assert_eq!(since.len(), 1);
        assert_eq!(since[0].0, "b");
        assert_eq!(cloud.changes_since("z", again).0, vec![]);
        assert_eq!((cloud.len("z"), cloud.len("other"), cloud.len("none")), (2, 1, 0));
        assert_eq!(cloud.get("z", "a").map(|s| s.bytes), Some(vec![2]));
    }
}
