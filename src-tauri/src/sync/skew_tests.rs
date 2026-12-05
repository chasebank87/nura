//! Mixed app versions on one zone (ticket 20, spec "Schema changes"). A newer build adds a synced column,
//! writes values no SQLite type holds and adds top-level keys. This build keeps all of it and sends it back
//! unchanged when it edits the same row, so nothing the newer build wrote is lost.
//!
//! A newer build can't run in this test suite, so its records are made by hand from a row, the way that
//! build would seal them. `transport_tests` has the drill across the whole transport.

use ciborium::value::Value;

use super::{
    fake_cloud::{FakeCloud, settle},
    hlc::{self, Hlc},
    merge_tests::{customer, edit, pair, value},
    record::{self, Field, Record, SYNC_FORMAT, ZoneHeader},
};
use crate::{
    records::{self, customers, trash},
    row,
    vault::attempts::now,
};

/// A clock from `device` that is newer than anything the test wrote so far.
fn later(device: u64, step: u64) -> Hlc {
    Hlc { ms: hlc::wall_ms() + 1000 * step, counter: 0, device }
}

/// The record a newer build (format 2) sends for this row: a new `nickname` column, `notes` as a CBOR map
/// (rich text, say) that no SQLite type holds, and a new top-level key.
pub(super) fn from_newer_build(base: &Record, at: Hlc, nickname: &str) -> Record {
    let mut newer = base.clone();
    newer.format = SYNC_FORMAT + 1;
    newer.values.insert("nickname".into(), Field::Text(nickname.into()));
    newer.clocks.insert("nickname".into(), at);
    let rich = Value::Map(vec![(Value::Text("text".into()), Value::Text("Prefers mornings".into()))]);
    newer.values.insert("notes".into(), Field::Other(rich));
    newer.clocks.insert("notes".into(), at);
    newer.extra = vec![(Value::Text("origin".into()), Value::Text("drill".into()))];
    newer
}

fn kept_rows(db: &rusqlite::Connection) -> u64 {
    records::count(db, "SELECT count(*) FROM sync_unknown", []).unwrap()
}

#[test]
fn an_edit_here_sends_back_every_field_a_newer_build_wrote() {
    let cloud = FakeCloud::new();
    let (mut newer, mut older) = pair(&cloud);
    let id = customer(&mut newer);
    settle(&mut [&mut newer, &mut older]);
    let base = newer.record("customer", &id).unwrap();
    let at = later(newer.device(), 1);
    let applied = older.apply(vec![from_newer_build(&base, at, "Annie")]).unwrap();
    assert_eq!(applied.ignored, 0);
    // What this build knows is untouched, and the rest is kept.
    assert_eq!(value(&older.db, "customer", &id, "name"), "Ada Lark");
    assert_eq!(kept_rows(&older.db), 1);

    // The older build edits another field of the same row.
    edit(&mut older.db, "customer", &id, row! { "phone" => "555 0142" });
    let out = older.record("customer", &id).unwrap();
    assert_eq!(out.format, SYNC_FORMAT + 1, "the newer format number goes back out");
    assert_eq!(out.values.get("nickname"), Some(&Field::Text("Annie".into())));
    assert_eq!(out.clocks.get("nickname"), Some(&at), "with the clock it came with");
    assert!(matches!(out.values.get("notes"), Some(Field::Other(_))), "the rich notes too");
    assert_eq!(out.clocks.get("notes"), Some(&at));
    assert_eq!(out.extra, vec![(Value::Text("origin".into()), Value::Text("drill".into()))]);
    assert_eq!(out.values.get("phone"), Some(&Field::Text("555 0142".into())));
    // Sealed and opened again, nothing is lost on the way through iCloud.
    let sealed = record::seal(&older.keys, &out).unwrap();
    let opened = record::open(&older.keys, &sealed.zone, &sealed.name, &sealed.bytes).unwrap();
    assert_eq!(opened, out);

    // An edit here to a field the newer build also wrote is newer, and it wins as in any merge.
    edit(&mut older.db, "customer", &id, row! { "notes" => "Call after 10" });
    let out = older.record("customer", &id).unwrap();
    assert_eq!(out.values.get("notes"), Some(&Field::Text("Call after 10".into())));
    assert!(out.clocks["notes"] > at);
    assert_eq!(out.values.get("nickname"), Some(&Field::Text("Annie".into())), "the new column stays");
}

#[test]
fn a_later_value_from_the_newer_build_replaces_the_kept_one_and_a_replayed_older_one_does_not() {
    let cloud = FakeCloud::new();
    let (mut newer, mut older) = pair(&cloud);
    let id = customer(&mut newer);
    settle(&mut [&mut newer, &mut older]);
    let base = newer.record("customer", &id).unwrap();
    let first = from_newer_build(&base, later(newer.device(), 1), "Annie");
    let second = from_newer_build(&base, later(newer.device(), 2), "Ann");
    older.apply(vec![second.clone()]).unwrap();
    // The older copy arrives late, as a replay or a delayed fetch.
    older.apply(vec![first]).unwrap();
    let out = older.record("customer", &id).unwrap();
    assert_eq!(out.values.get("nickname"), Some(&Field::Text("Ann".into())));
    assert_eq!(out.clocks.get("nickname"), second.clocks.get("nickname"));
}

#[test]
fn a_replayed_old_record_changes_nothing() {
    let cloud = FakeCloud::new();
    let (mut a, mut b) = pair(&cloud);
    let id = customer(&mut a);
    edit(&mut a.db, "customer", &id, row! { "phone" => "555 0101" });
    let old = a.record("customer", &id).unwrap();
    edit(&mut a.db, "customer", &id, row! { "phone" => "555 0102" });
    settle(&mut [&mut a, &mut b]);
    let before = b.record("customer", &id).unwrap();
    let applied = b.apply(vec![old]).unwrap();
    assert_eq!((applied.changed, applied.unchanged), (0, 1));
    assert_eq!(value(&b.db, "customer", &id, "phone"), "555 0102");
    assert_eq!(b.record("customer", &id).unwrap(), before);
}

#[test]
fn a_row_removed_for_good_takes_what_it_kept_with_it() {
    let cloud = FakeCloud::new();
    let (mut newer, mut older) = pair(&cloud);
    let id = customer(&mut newer);
    settle(&mut [&mut newer, &mut older]);
    let base = newer.record("customer", &id).unwrap();
    older.apply(vec![from_newer_build(&base, later(newer.device(), 1), "Annie")]).unwrap();
    // A setting from the newer build with a column this build lacks.
    older.db.execute("INSERT INTO setting (name, value) VALUES ('theme', 'dark')", []).unwrap();
    let mut theme = older.record("setting", "theme").unwrap();
    let at = later(newer.device(), 2);
    theme.values.insert("scope".into(), Field::Text("all".into()));
    theme.clocks.insert("scope".into(), at);
    theme.clocks.insert("value".into(), at);
    older.apply(vec![theme]).unwrap();
    assert_eq!(kept_rows(&older.db), 2);

    // A purge here, whether the trash expired or the passphrase did it, leaves nothing behind.
    customers::delete(&mut older.db, &id).unwrap();
    trash::purge_expired(&mut older.db, now() as i64 + 31 * 24 * 60 * 60).unwrap();
    assert_eq!(kept_rows(&older.db), 1);
    older.db.execute("DELETE FROM setting WHERE name = 'theme'", []).unwrap();
    assert_eq!(kept_rows(&older.db), 0);
    // A fetched record for a row purged here keeps nothing either.
    older.apply(vec![from_newer_build(&base, later(newer.device(), 3), "Annie")]).unwrap();
    assert_eq!(kept_rows(&older.db), 0);
}

#[test]
fn the_zone_header_only_goes_up() {
    let header = |sync_format, min_reader| ZoneHeader { sync_format, min_reader, extra: vec![] };
    // A newer build raises both numbers and keeps keys it doesn't know.
    let mut zone = header(1, 1);
    zone.extra = vec![(Value::Text("note".into()), Value::Bool(true))];
    let up = zone.raised(&header(2, 2)).unwrap();
    assert_eq!((up.sync_format, up.min_reader), (2, 2));
    assert_eq!(up.extra, zone.extra);
    // An older build lowers nothing, and an equal one has nothing to say.
    assert_eq!(header(2, 2).raised(&header(1, 1)), None);
    assert_eq!(header(1, 1).raised(&header(1, 1)), None);
    // A build that writes format 3 but still lets format 2 send keeps the zone's higher reader number.
    let up = header(2, 2).raised(&header(3, 1)).unwrap();
    assert_eq!((up.sync_format, up.min_reader), (3, 2));
    // A build that may not send to the zone changes nothing.
    assert_eq!(header(3, 3).raised(&header(2, 2)), None);
    assert!(record::may_send_as(Some(&header(3, 3)), 2).is_err());
    assert!(record::may_send_as(Some(&header(3, 2)), 2).is_ok());
}
