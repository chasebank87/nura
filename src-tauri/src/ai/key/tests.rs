use std::{collections::BTreeMap, fs, path::Path, sync::Mutex};

use serde_json::json;

use super::*;
use crate::ai::transport::fake::{Fake, Script};

/// A synthetic key in OpenRouter's shape. It was never issued.
const KEY: &str = "sk-or-v1-5ynth371c5ynth371c5ynth371c5ynth371c5ynth371c5ynth371c0000";
/// A synthetic code from the sign-in page.
const CODE: &str = "c0de-5ynth371c-0000";
/// The key a synthetic code trades for. It was never issued either.
const EXCHANGED: &str = "sk-or-v1-exchange5ynth371cexchange5ynth371cexchange5ynth371c00001111";
const NOW: i64 = 1_796_000_000;
const DAY: i64 = 24 * 3600;

/// The Keychain and the sign-in in memory. Each reply is scripted.
struct FakeKeys {
    state: Mutex<State>,
}

struct State {
    /// Whether a sign-in was started, so a code can be traded.
    started: bool,
    /// The status the exchange returns; on 200 the key `EXCHANGED` waits.
    exchange: i32,
    /// The check's status and the key data it returns on 200.
    check: (i32, Value),
    commit: i32,
    staged: Option<String>,
    stored: Option<(String, i64)>,
    /// Every text Swift was handed, for the check that it got the trimmed field.
    handed: Vec<String>,
    checked: usize,
}

impl FakeKeys {
    fn new(check: (i32, Value)) -> Self {
        FakeKeys {
            state: Mutex::new(State {
                started: false,
                exchange: 200,
                check,
                commit: 0,
                staged: None,
                stored: None,
                handed: vec![],
                checked: 0,
            }),
        }
    }

    fn regular() -> Self {
        Self::new((200, key_data(false, json!(null))))
    }

    fn with(self, change: impl FnOnce(&mut State)) -> Self {
        change(&mut self.state.lock().unwrap());
        self
    }

    fn stored(&self) -> Option<String> {
        self.state.lock().unwrap().stored.as_ref().map(|(k, _)| k.clone())
    }

    fn staged(&self) -> Option<String> {
        self.state.lock().unwrap().staged.clone()
    }

    fn checked(&self) -> usize {
        self.state.lock().unwrap().checked
    }
}

impl Keys for FakeKeys {
    fn begin(&self, _open: bool) -> Option<String> {
        self.state.lock().unwrap().started = true;
        Some("https://openrouter.ai/auth".into())
    }

    fn stage(&self, key: &[u8]) -> bool {
        let mut state = self.state.lock().unwrap();
        let key = String::from_utf8(key.to_vec()).unwrap();
        state.handed.push(key.clone());
        state.staged = Some(key);
        true
    }

    fn exchange(&self, code: &[u8]) -> i32 {
        let mut state = self.state.lock().unwrap();
        state.handed.push(String::from_utf8(code.to_vec()).unwrap());
        if !state.started {
            return -9;
        }
        if state.exchange == 200 {
            state.staged = Some(EXCHANGED.into());
        }
        state.exchange
    }

    fn check(&self) -> (i32, Vec<u8>) {
        let mut state = self.state.lock().unwrap();
        state.checked += 1;
        if state.staged.is_none() {
            return (-7, vec![]);
        }
        let (status, data) = state.check.clone();
        (status, if status == 200 { data.to_string().into_bytes() } else { vec![] })
    }

    fn commit(&self) -> i32 {
        let mut state = self.state.lock().unwrap();
        let Some(key) = state.staged.take() else { return 1 };
        if state.commit == 0 {
            state.stored = Some((key, NOW));
        }
        state.commit
    }

    fn discard(&self) {
        self.state.lock().unwrap().staged = None;
    }

    fn remove(&self) -> bool {
        self.state.lock().unwrap().stored = None;
        true
    }

    fn saved(&self) -> Option<Option<i64>> {
        Some(self.state.lock().unwrap().stored.as_ref().map(|(_, at)| *at))
    }
}

/// What Swift hands Rust after a check: the key's limits and kind, nothing else.
fn key_data(management: bool, reset: Value) -> Value {
    json!({
        "limit": 5.0,
        "limit_remaining": 4.25,
        "limit_reset": reset,
        "expires_at": "2027-12-01T00:00:00Z",
        "is_management_key": management,
    })
}

fn field(text: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(text.as_bytes().to_vec())
}

fn refusal(saving: &Saving) -> (Refusal, Option<Failure>) {
    match saving {
        Saving::Refused { reason, failure } => (*reason, *failure),
        Saving::Saved { .. } => panic!("saved"),
    }
}

#[test]
fn a_pasted_management_key_is_refused_and_the_keychain_stays_empty() {
    let keys = FakeKeys::new((200, key_data(true, json!(null))));
    let saving = save(&keys, &mut field(KEY), NOW);
    assert_eq!(refusal(&saving), (Refusal::ManagementKey, None));
    assert_eq!(keys.stored(), None, "nothing stored");
    assert_eq!(keys.staged(), None, "nothing left waiting either");
    // OpenRouter's earlier name for the same kind of key.
    let keys = FakeKeys::new((200, json!({ "is_provisioning_key": true, "limit": null })));
    assert_eq!(refusal(&save(&keys, &mut field(KEY), NOW)).0, Refusal::ManagementKey);
    assert_eq!(keys.stored(), None);
}

/// Every field `save` reads from the check passes Swift's filter, so a management key under either name
/// reaches the refusal.
#[test]
fn swift_hands_rust_every_field_the_check_reads() {
    let swift = include_str!("../../../swift/shared/AiRequest.swift");
    let kept = swift.split("var kept").nth(1).and_then(|s| s.split("] {").next()).expect("the kept list");
    let source = include_str!("../key.rs");
    let read: Vec<&str> = source.split("data[\"").skip(1).filter_map(|s| s.split('"').next()).collect();
    for name in
        ["is_management_key", "is_provisioning_key", "limit", "limit_remaining", "limit_reset", "expires_at"]
    {
        assert!(read.contains(&name), "key.rs reads {name}");
    }
    for name in read {
        assert!(kept.contains(&format!("\"{name}\"")), "AiRequest.swift drops {name}");
    }
}

#[test]
fn a_pasted_key_is_checked_then_stored_with_its_limits() {
    let keys = FakeKeys::regular();
    let saving = save(&keys, &mut field(&format!("  {KEY}\n")), NOW);
    let Saving::Saved { key } = saving else { panic!("{saving:?}") };
    assert_eq!(keys.stored().as_deref(), Some(KEY));
    assert_eq!(keys.state.lock().unwrap().handed, [KEY], "Swift got the field without its spaces");
    assert_eq!(keys.checked(), 1);
    assert_eq!(key.saved_at, Some(NOW));
    assert!(!key.remind);
    assert_eq!(
        key.limits,
        Some(Limits {
            limit: Some(5.0),
            limit_remaining: Some(4.25),
            limit_reset: None,
            expires_at: Some("2027-12-01T00:00:00Z".into()),
        })
    );
    let page = serde_json::to_value(Saving::Saved { key }).unwrap();
    assert_eq!(page["outcome"], "saved");
    assert_eq!(page["key"]["limits"]["limit_reset"], Value::Null, "a total limit reaches the page as null");
    assert!(!page.to_string().contains(KEY), "the page never gets the key");
}

#[test]
fn a_code_is_traded_in_swift_then_checked_and_stored() {
    let keys = FakeKeys::regular();
    assert!(keys.begin(true).is_some());
    let Saving::Saved { key } = save(&keys, &mut field(CODE), NOW) else { panic!("refused") };
    assert_eq!(keys.stored().as_deref(), Some(EXCHANGED));
    assert!(!serde_json::to_string(&key).unwrap().contains(EXCHANGED));
}

#[test]
fn a_wrong_or_expired_code_shows_an_error_and_stores_nothing() {
    for status in [400, 401, 403, 404, 409, 410] {
        let keys = FakeKeys::regular().with(|s| {
            s.started = true;
            s.exchange = status;
        });
        assert_eq!(refusal(&save(&keys, &mut field(CODE), NOW)), (Refusal::BadCode, None), "{status}");
        assert_eq!((keys.stored(), keys.staged(), keys.checked()), (None, None, 0), "{status}");
    }
    // A code with no sign-in started on this device, such as after the app restarted.
    let keys = FakeKeys::regular();
    assert_eq!(refusal(&save(&keys, &mut field(CODE), NOW)), (Refusal::NotStarted, None));
    assert_eq!(keys.stored(), None);
    // No connection, a timeout, a server error and a reply with no key.
    for (status, failure) in [
        (-1, Failure::Offline),
        (-4, Failure::Timeout),
        (-10, Failure::Malformed),
        (429, Failure::Busy),
        (500, Failure::Upstream),
    ] {
        let keys = FakeKeys::regular().with(|s| {
            s.started = true;
            s.exchange = status;
        });
        assert_eq!(refusal(&save(&keys, &mut field(CODE), NOW)), (Refusal::Unreachable, Some(failure)));
        assert_eq!(keys.stored(), None);
    }
}

#[test]
fn a_key_openrouter_refuses_or_a_failed_check_stores_nothing() {
    for (check, expected) in [
        ((401, json!(null)), (Refusal::BadKey, None)),
        ((403, json!(null)), (Refusal::BadKey, None)),
        ((-1, json!(null)), (Refusal::Unreachable, Some(Failure::Offline))),
        ((-2, json!(null)), (Refusal::Unreachable, Some(Failure::Redirect))),
        ((502, json!(null)), (Refusal::Unreachable, Some(Failure::Unavailable))),
        ((200, json!("not an object")), (Refusal::Unreachable, Some(Failure::Malformed))),
    ] {
        let keys = FakeKeys::new(check.clone());
        assert_eq!(refusal(&save(&keys, &mut field(KEY), NOW)), expected, "{check:?}");
        assert_eq!((keys.stored(), keys.staged()), (None, None), "{check:?}");
    }
    let keys = FakeKeys::regular().with(|s| s.commit = -1);
    assert_eq!(refusal(&save(&keys, &mut field(KEY), NOW)), (Refusal::Keychain, None));
    assert_eq!((keys.stored(), keys.staged()), (None, None));
}

#[test]
fn text_that_is_neither_a_key_nor_a_code_goes_nowhere() {
    for text in ["", "   \n", "sk-or-v1 with spaces", "c\u{f6}de", &"x".repeat(LONGEST + 1)] {
        let keys = FakeKeys::regular();
        assert_eq!(refusal(&save(&keys, &mut field(text), NOW)), (Refusal::Unreadable, None), "{text:?}");
        assert!(keys.state.lock().unwrap().handed.is_empty(), "{text:?} reached Swift");
        assert_eq!(keys.checked(), 0);
    }
    assert_eq!(pasted(b"sk-or-v1-abc"), Some((Pasted::Key, &b"sk-or-v1-abc"[..])));
    assert_eq!(pasted(b" abc-123 "), Some((Pasted::Code, &b"abc-123"[..])));
}

/// Every byte the buffer ever held, including spare capacity.
fn whole(buffer: &Zeroizing<Vec<u8>>) -> &[u8] {
    // SAFETY: the buffer owns `capacity` bytes, and zeroizing wrote every one of them.
    unsafe { std::slice::from_raw_parts(buffer.as_ptr(), buffer.capacity()) }
}

#[test]
fn ai_key_save_zeroizes_its_copy_after_the_swift_call() {
    let cases: [(FakeKeys, &str); 4] = [
        (FakeKeys::regular(), KEY),
        (FakeKeys::new((200, key_data(true, json!(null)))), KEY),
        (FakeKeys::regular().with(|s| s.started = true), CODE),
        (FakeKeys::regular(), CODE),
    ];
    for (keys, text) in cases {
        let mut input = field(text);
        let capacity = input.capacity();
        save(&keys, &mut input, NOW);
        assert_eq!(keys.state.lock().unwrap().handed, [text], "Swift got the text first");
        assert!(input.is_empty(), "{text}");
        assert_eq!(input.capacity(), capacity, "the same buffer, not a new one");
        assert!(whole(&input).iter().all(|b| *b == 0), "{text} left bytes behind");
    }
    // The command hands the IPC string's own buffer over, so there is no second copy to forget.
    let text = String::from(KEY);
    let at = text.as_ptr();
    assert_eq!(Zeroizing::new(text.into_bytes()).as_ptr(), at);
}

#[test]
fn the_pasted_text_never_reaches_a_log_or_a_format_macro() {
    let source = include_str!("../key.rs");
    let swift = include_str!("../../../swift/shared/AiKey.swift");
    for word in
        ["println!", "eprintln!", "dbg!", "log::", concat!("trac", "ing::"), "panic!", "format!", "write!"]
    {
        assert!(!source.contains(word), "key.rs uses {word}");
    }
    for word in ["print(", "NSLog", "os_log", "Logger(", "debugPrint", "dump("] {
        assert!(!swift.contains(word), "AiKey.swift uses {word}");
    }
    // The command's only use of the text is to hand it over.
    let command =
        source.split("pub async fn ai_key_save").nth(1).unwrap().split("#[tauri::command]").next().unwrap();
    assert_eq!(command.matches("input").count(), 4, "{command}");
}

#[test]
fn a_total_limit_has_no_reset_and_odd_values_are_dropped() {
    assert_eq!(limits(&key_data(false, json!(null))).limit_reset, None);
    assert_eq!(limits(&key_data(false, json!("monthly"))).limit_reset.as_deref(), Some("monthly"));
    let odd = json!({
        "limit": "5",
        "limit_remaining": null,
        "limit_reset": "Every <b>day</b>",
        "expires_at": "next week",
        "label": KEY,
    });
    assert_eq!(limits(&odd), Limits::default());
}

#[test]
fn the_rotation_reminder_comes_365_days_after_the_key_was_saved() {
    assert!(!remind(NOW, NOW));
    assert!(!remind(NOW, NOW + 364 * DAY));
    assert!(!remind(NOW, NOW + 365 * DAY - 1));
    assert!(remind(NOW, NOW + 365 * DAY));
    assert!(remind(NOW, NOW + 400 * DAY));
    let keys = FakeKeys::regular();
    save(&keys, &mut field(KEY), NOW);
    let reply = Script::body(200, &json!({ "data": key_data(false, json!("weekly")) }).to_string());
    let shown = status(&keys, &Fake::new([reply]), NOW + 364 * DAY, true);
    assert!(!shown.remind);
    let reply = Script::body(200, &json!({ "data": key_data(false, json!("weekly")) }).to_string());
    let shown = status(&keys, &Fake::new([reply]), NOW + 365 * DAY, true);
    assert!(shown.remind);
    assert_eq!(shown.saved_at, Some(NOW));
    assert_eq!(shown.limits.unwrap().limit_reset.as_deref(), Some("weekly"));
}

#[test]
fn status_asks_openrouter_only_when_there_is_a_key() {
    let keys = FakeKeys::regular();
    let fake = Fake::new([]);
    assert_eq!(
        status(&keys, &fake, NOW, true),
        KeyStatus { failure: Some(Failure::NoKey), ..KeyStatus::default() }
    );
    assert!(fake.sent().is_empty());
    save(&keys, &mut field(KEY), NOW);
    let fake = Fake::new([Script::body(401, "{}")]);
    let shown = status(&keys, &fake, NOW, true);
    assert_eq!(fake.sent(), [("GET", "/api/v1/key", vec![])]);
    assert_eq!((shown.failure, shown.limits), (Some(Failure::BadKey), None));
    // With the assistant off on this device, Settings shows the saved key without asking OpenRouter.
    let fake = Fake::new([]);
    let shown = status(&keys, &fake, NOW, false);
    assert!(fake.sent().is_empty());
    assert_eq!((shown.saved_at, shown.failure, shown.limits), (Some(NOW), None, None));
}

#[test]
fn turning_ai_off_keeps_the_key_and_remove_key_deletes_it() {
    let db = crate::vault::db::memory();
    let keys = FakeKeys::regular();
    crate::ai::turn(&db, true).unwrap();
    save(&keys, &mut field(KEY), NOW);
    crate::ai::turn(&db, false).unwrap();
    assert!(!crate::ai::enabled(&db).unwrap());
    assert_eq!(keys.stored().as_deref(), Some(KEY), "off keeps the key");
    assert!(keys.remove());
    assert_eq!(keys.saved(), Some(None));
    // The next request fails with `no_key`, which the page words as the no-key copy.
    let fake = Fake::new([]);
    assert_eq!(status(&keys, &fake, NOW, true).failure, Some(Failure::NoKey));
    assert!(fake.sent().is_empty());
    assert_eq!(serde_json::to_value(Failure::NoKey).unwrap(), "no_key");
}

/// Each file under `dir`, with its bytes.
fn files(dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, out);
        } else {
            out.insert(path.display().to_string(), fs::read(&path).unwrap());
        }
    }
}

#[test]
fn after_a_paste_no_vault_or_backup_file_holds_the_key() {
    use crate::vault::backup::{
        Kind,
        tests::{backed_up, filled},
    };

    let (dir, vault) = filled();
    let db = vault.require_open().unwrap();
    crate::ai::turn(db, true).unwrap();
    let keys = FakeKeys::regular();
    assert!(matches!(save(&keys, &mut field(KEY), NOW), Saving::Saved { .. }));
    assert_eq!(keys.stored().as_deref(), Some(KEY));
    // Every value in every table, read through the open vault.
    let values = crate::vault::db::every_value(db);
    assert!(values.iter().any(|(table, _)| table == "setting"), "the settings were read");
    for (table, value) in values {
        assert!(!value.windows(KEY.len()).any(|w| w == KEY.as_bytes()), "{table} holds the key");
    }
    backed_up(dir.path(), &vault, Kind::Manual, 1_800_000_000);
    let mut found = BTreeMap::new();
    files(dir.path(), &mut found);
    assert!(found.keys().any(|p| p.ends_with(".nurabackup")), "{:?}", found.keys());
    assert!(found.keys().any(|p| p.ends_with(".db")), "{:?}", found.keys());
    for needle in [KEY, &KEY[9..]] {
        for (path, bytes) in &found {
            assert!(!bytes.windows(needle.len()).any(|w| w == needle.as_bytes()), "{path} holds the key");
        }
    }
}

// The real Swift side. None of these opens a connection: they never call `exchange` or `check`.

#[test]
fn the_sign_in_address_has_a_challenge_and_the_label_and_nothing_else() {
    let keychain = Keychain { test: true };
    let first = keychain.begin(false).unwrap();
    let second = keychain.begin(false).unwrap();
    let (base, query) = first.split_once('?').unwrap();
    assert_eq!(base, "https://openrouter.ai/auth");
    let pairs: BTreeMap<&str, &str> = query.split('&').map(|p| p.split_once('=').unwrap()).collect();
    assert_eq!(
        pairs.keys().copied().collect::<Vec<_>>(),
        ["code_challenge", "code_challenge_method", "key_label"]
    );
    assert_eq!(pairs["code_challenge_method"], "S256");
    assert_eq!(pairs["key_label"], "Nura");
    let challenge = pairs["code_challenge"];
    assert_eq!(challenge.len(), 43, "base64url of a SHA-256, with no padding");
    assert!(challenge.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    assert_ne!(first, second, "each sign-in has its own verifier");
    for word in ["callback_url", "limit"] {
        assert!(!first.contains(word), "{word}");
    }
    if let Some(name) = crate::sync::bridge::device_name().filter(|n| n.len() > 2) {
        assert!(!first.contains(&name), "the device name");
    }
}

/// Run by hand on a Mac with a signed build: `cargo test --lib ai::key -- --ignored`. An unsigned test binary
/// has no Keychain access group, so the data protection Keychain refuses it (`errSecMissingEntitlement`).
#[test]
#[ignore = "needs a signed build with a Keychain access group"]
fn the_keychain_item_is_stored_and_removed_on_this_mac() {
    let keychain = Keychain { test: true };
    assert!(keychain.remove(), "the test item is cleaned up first");
    assert_eq!(keychain.saved(), Some(None));
    assert!(keychain.stage(KEY.as_bytes()));
    let stored = keychain.commit();
    let at = keychain.saved();
    assert!(keychain.remove(), "the test item is cleaned up after");
    assert_eq!(stored, 0, "the Keychain refused the item");
    let at = at.flatten().expect("saved");
    assert!((at - now()).abs() < 600, "{at}");
    assert_eq!(keychain.commit(), 1, "the waiting key was forgotten once stored");
    assert_eq!(keychain.saved(), Some(None));
}

/// A synthetic PKCE verifier. Swift makes the real one and keeps it, so Rust never holds it.
const VERIFIER: &str = "v3r1f13r-5ynth371c-5ynth371c-5ynth371c-0000";

#[test]
fn what_nura_sent_after_a_session_with_a_code_exchange_holds_no_key_code_or_verifier() {
    use crate::ai::{
        outbound::{Blocked, Match},
        sent::{self, tests as fixtures},
    };
    let keys = FakeKeys::regular();
    keys.begin(false).unwrap();
    assert!(matches!(save(&keys, &mut field(CODE), NOW), Saving::Saved { .. }));
    assert_eq!(keys.stored().as_deref(), Some(EXCHANGED));
    let db = fixtures::db();
    let fake = Fake::new([
        Script::Reply { status: 429, chunks: vec![], retry_after: Some(0) },
        fixtures::answered(0.002),
        Script::Fail(Failure::Cancelled),
        Script::body(401, r#"{"error":{"code":401,"message":"No auth credentials found"}}"#),
    ]);
    let call = fixtures::call();
    let body = fixtures::body();
    for _ in 0..3 {
        sent::send_with_retries(
            &db,
            &fake,
            &fixtures::prices(),
            &call,
            Ok(&body),
            &|| true,
            &mut |_| true,
            &mut |_| {},
        );
    }
    let blocked = Err(Blocked::Tripwire(Match::Name));
    sent::send(&db, &fake, &fixtures::prices(), &call, blocked, false, &|| true, &mut |_| {});
    let rows = fixtures::rows(&db);
    assert_eq!(rows.len(), 5, "{rows:?}");
    let values = crate::vault::db::every_value(&db.lock().unwrap());
    let egress: Vec<_> = values.iter().filter(|(table, _)| table == "ai_egress").collect();
    assert!(egress.len() > 10, "the rows were read");
    for needle in [KEY, EXCHANGED, CODE, VERIFIER, "sk-or-", "verifier", "code_challenge"] {
        for (_, value) in &egress {
            assert!(!value.windows(needle.len()).any(|w| w == needle.as_bytes()), "ai_egress holds {needle}");
        }
    }
}
