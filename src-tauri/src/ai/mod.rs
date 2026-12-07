//! The Nura assistant. It is off until the user turns it on, on each device.
//!
//! - `egress` names what each vault column may become when it leaves the device.
//! - `project` declares every read as data and checks it against `egress`. It alone holds SQL.
//! - `wire` has the only types a request body can hold.
//! - `outbound` builds the four kinds of request body.
//! - `handles` mints, stores and resolves the handles of each conversation.
//! - `agg` is the release policy for aggregates and the only maker of a `Cell`. `age` works out birthdays.
//! - `tools` is the registry of tools the model may call. `compliance` holds the enrollment calendar.
//! - `insights` builds the weekly digest on the device, with the assistant on or off. `plan` builds the
//!   week's sales plan from fixed playbooks, and writes the rows the user approves. `compare` ranks CMS plans
//!   for a client on the device and builds the comparison card; it sends nothing.
//! - `transport` sends an `Outbound` to OpenRouter through Swift and reads the stream back.
//! - `agent` runs a chat turn: replay, send, stream, one tool call at a time. `figures` fills in the `⟦f_⟧`
//!   figures and `src_` chips the model wrote, and labels the numbers it wrote bare.
//! - `key` connects this device's OpenRouter key, which lives only in its Keychain. `prefs` holds the rest of
//!   the Settings page: model, account checklist, narrator, commission figures and the release config.
//! - `structured` sends the calls that aren't chat and get a JSON reply: the digest narration and the news
//!   quarantine.
//! - `research` holds web research's allowed domains, its switch and the citation filter. The model proposes a
//!   search; it runs, in a request of its own, only after the user confirms its scope.
//! - `sent` writes the `ai_egress` row of each attempt before its bytes go to Swift, and `budget` holds the
//!   monthly cap, the reserve each call takes, and the limits on one turn.
//! - `vault_index` holds `VaultIndex` and `redact::FreeTextIndex`, built at unlock and dropped at lock.
//!   `redact` applies the rules to what the user types, and `tripwire` scans every finished body.
//! - `mcp` serves the MCP-offered tools to other AI apps on the Mac through the `nura-mcp` stdio relay, with
//!   tighter release limits, a pairing per code signature and an `ai_egress` row for each result.
//! - `canary`, in tests only, sends a vault of canaries through every tool and every request kind.

pub mod age;
pub mod agent;
pub mod agg;
pub mod budget;
#[cfg(test)]
pub(crate) mod canary;
pub mod compare;
pub mod compliance;
pub mod egress;
pub mod figures;
pub mod handles;
pub mod insights;
pub mod key;
pub mod lint;
pub mod mcp;
pub mod news;
pub mod plan;
// The closed sets are whole now. Tools in later tickets make the values that tests here don't.
#[cfg_attr(test, allow(dead_code))]
pub mod outbound;
pub mod prefs;
pub mod project;
pub mod redact;
pub mod research;
pub mod sent;
pub mod structured;
pub mod tools;
// Tests here use the fake transport.
#[cfg_attr(test, allow(dead_code))]
pub mod transport;
pub mod tripwire;
pub mod vault_index;
#[cfg_attr(test, allow(dead_code))]
pub mod wire;

use rusqlite::Connection;

use crate::{
    app::{App, write},
    error::Result,
    records::settings,
};

/// Fills `bytes` from the system's random source: handle codes, call ids, session ids and the order `rows()`
/// gives. A test thread can draw in order instead, so two runs compare byte for byte.
pub fn draw(bytes: &mut [u8]) -> std::result::Result<(), getrandom::Error> {
    #[cfg(test)]
    if let Some(n) = ORDERED.with(|o| o.get().inspect(|n| o.set(Some(n + 1)))) {
        // splitmix64 over the count: distinct codes in a fixed order.
        let mut x = n;
        for chunk in bytes.chunks_mut(8) {
            x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = x;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
        }
        return Ok(());
    }
    getrandom::getrandom(bytes)
}

#[cfg(test)]
thread_local! {
    static ORDERED: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Makes this test thread's draws count up from the start, so a second run draws the same codes.
#[cfg(test)]
pub fn draw_in_order() {
    ORDERED.with(|o| o.set(Some(0)));
}

/// The setting that turns the assistant on. It stays on this device, so each device opts in on its own.
pub const ENABLED: &str = "ai.enabled";

/// Whether the user turned the assistant on for this device. A missing or unknown value means off.
pub fn enabled(db: &Connection) -> Result<bool> {
    Ok(settings::get(db, ENABLED)?.as_deref() == Some("1"))
}

/// Turns the assistant on or off for this device. Off cancels running turns, and keeps the key and every
/// conversation and insight. On builds the indexes the redactor and tripwire read, as an unlock does.
pub fn turn(db: &Connection, on: bool) -> Result<()> {
    settings::set(db, ENABLED, if on { "1" } else { "0" })?;
    if on {
        prefs::claim_narrator(db)?;
        vault_index::build(db)?;
    } else {
        transport::cancel_all();
        vault_index::forget();
    }
    Ok(())
}

/// At unlock: builds the indexes when the assistant is on. With it off nothing is sent, so none are kept.
pub fn unlocked(db: &Connection) -> Result<()> {
    if enabled(db)? {
        vault_index::build(db)?;
    }
    Ok(())
}

/// At lock: drops the indexes.
pub fn locked() {
    vault_index::forget();
}

/// The assistant's switch. The page asks for consent before it turns it on.
#[tauri::command]
pub async fn ai_enabled_set(shared: App<'_>, on: bool) -> Result<bool> {
    write(&shared, move |db| {
        turn(db, on)?;
        enabled(db)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::db::memory;

    #[test]
    fn the_assistant_is_off_until_turned_on() {
        let db = memory();
        assert!(!enabled(&db).unwrap());
        settings::set(&db, ENABLED, "yes").unwrap();
        assert!(!enabled(&db).unwrap());
        settings::set(&db, ENABLED, "1").unwrap();
        assert!(enabled(&db).unwrap());
        settings::set(&db, ENABLED, "0").unwrap();
        assert!(!enabled(&db).unwrap());
    }

    #[test]
    fn the_switch_stays_on_this_device() {
        let setting = crate::sync::classes::table("setting").unwrap();
        assert!(!setting.syncs_key(ENABLED));
    }
}
