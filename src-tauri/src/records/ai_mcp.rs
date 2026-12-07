//! The pairings of other AI apps with the MCP relay (`ai_mcp_client`, spec §5.4, §9.2), and the conversation
//! each app's calls run in. The table stays on this Mac: pairings belong to the Mac that runs the relay.
//! `src/ai/` holds no SQL, so `ai::mcp` keeps its rows through these functions.
//!
//! A pairing is keyed on the app's code signature (team ID and bundle ID), never on the name the app gives
//! itself. An unverified app is never stored, so it never matches a pairing.

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use super::{Batch, assistant, create_automatic};
use crate::{error::Result, row};

/// One paired app as Settings lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Client {
    pub signer: String,
    /// The verified name, such as "Claude Desktop (signed by Anthropic PBC)".
    pub name: String,
    pub allowed: bool,
    /// Unix seconds of its last call, if it made one.
    pub last_used: Option<i64>,
}

fn client_of(r: &rusqlite::Row) -> rusqlite::Result<Client> {
    Ok(Client { signer: r.get(0)?, name: r.get(1)?, allowed: r.get(2)?, last_used: r.get(3)? })
}

/// The pairing of one signer, if the user answered for it.
pub fn client(db: &Connection, signer: &str) -> Result<Option<Client>> {
    Ok(db
        .prepare_cached(
            "SELECT signer, display_name, allowed, last_used FROM ai_mcp_client WHERE signer = ?1",
        )?
        .query_row([signer], client_of)
        .optional()?)
}

/// Stores the user's answer for a signer. A second answer replaces the first.
pub fn decide(db: &Connection, signer: &str, name: &str, allowed: bool) -> Result<()> {
    db.prepare_cached(
        "INSERT INTO ai_mcp_client (signer, display_name, allowed) VALUES (?1, ?2, ?3)
         ON CONFLICT (signer) DO UPDATE SET display_name = excluded.display_name, allowed = excluded.allowed",
    )?
    .execute(params![signer, name, allowed])?;
    Ok(())
}

/// Notes a call from a paired app, with the name its signature gives now.
pub fn used(db: &Connection, signer: &str, name: &str, at: i64) -> Result<()> {
    db.prepare_cached("UPDATE ai_mcp_client SET display_name = ?2, last_used = ?3 WHERE signer = ?1")?
        .execute(params![signer, name, at])?;
    Ok(())
}

/// Every app the user answered for, the most recently used first.
pub fn clients(db: &Connection) -> Result<Vec<Client>> {
    let mut query = db.prepare_cached(
        "SELECT signer, display_name, allowed, last_used FROM ai_mcp_client
         ORDER BY last_used IS NULL, last_used DESC, display_name",
    )?;
    let found = query.query_map([], client_of)?;
    Ok(found.collect::<rusqlite::Result<_>>()?)
}

/// Removes a pairing, so the app asks again on its next call. Returns whether there was one.
pub fn forget(db: &Connection, signer: &str) -> Result<bool> {
    Ok(db.prepare_cached("DELETE FROM ai_mcp_client WHERE signer = ?1")?.execute([signer])? > 0)
}

/// The id of one app's conversation on one day, whether or not it exists yet.
pub fn conversation_id(key: &str, day: &str) -> String {
    super::automatic_id(&["ai-mcp", key, day])
}

/// The conversation one app's calls run in on one day: its handles, its pinned snapshot and its release
/// ledger, so the ledger is daily and per app. Its id comes from the app's key and the day, so every call
/// that day finds it. It holds no message, so the chat history never lists it.
pub fn conversation(batch: &Batch, key: &str, day: &str) -> Result<String> {
    let id = conversation_id(key, day);
    create_automatic(batch, assistant::CONVERSATION, row! { "id" => id, "public_only" => false })?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::db::memory;

    #[test]
    fn a_pairing_is_stored_by_signer_and_can_be_forgotten() {
        let db = memory();
        assert_eq!(client(&db, "TEAM1:com.example.chat").unwrap(), None);
        decide(&db, "TEAM1:com.example.chat", "Example Chat (signed by Example)", true).unwrap();
        decide(&db, "TEAM2:com.example.other", "Other (signed by Other)", false).unwrap();
        used(&db, "TEAM1:com.example.chat", "Example Chat 2 (signed by Example)", 100).unwrap();
        let found = client(&db, "TEAM1:com.example.chat").unwrap().unwrap();
        assert!(found.allowed);
        assert_eq!((found.name.as_str(), found.last_used), ("Example Chat 2 (signed by Example)", Some(100)));
        let listed: Vec<String> = clients(&db).unwrap().into_iter().map(|c| c.signer).collect();
        assert_eq!(listed, ["TEAM1:com.example.chat", "TEAM2:com.example.other"]);
        assert!(forget(&db, "TEAM1:com.example.chat").unwrap());
        assert!(!forget(&db, "TEAM1:com.example.chat").unwrap());
        assert_eq!(client(&db, "TEAM1:com.example.chat").unwrap(), None);
    }

    #[test]
    fn an_app_gets_one_conversation_a_day_with_no_message() {
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Nura").unwrap();
        let first = conversation(&batch, "TEAM1:com.example.chat", "2026-12-07").unwrap();
        let again = conversation(&batch, "TEAM1:com.example.chat", "2026-12-07").unwrap();
        let next = conversation(&batch, "TEAM1:com.example.chat", "2026-12-08").unwrap();
        batch.commit(None).unwrap();
        assert_eq!(first, again);
        assert_ne!(first, next);
        assert_eq!(first, conversation_id("TEAM1:com.example.chat", "2026-12-07"));
        assert!(assistant::flags(&db, &first).is_ok());
        assert!(assistant::conversations(&db, "").unwrap().is_empty(), "the chat history doesn't list it");
    }
}
