//! `ai_render_token`: fills in a token the model wrote, on the device (`tools.md` §3.4). It lives outside
//! `src/ai/` so it can read record values, and `privacy::ai_never_imports_the_renderer` keeps `src/ai/`
//! from calling it, so a rendered value can't reach a request body.
//!
//! - `⟦p_x⟧` is the person's name; `⟦p_x.field⟧` is one of `first_name`, `last_name`, `phone`, `email` or
//!   `address`. The record is read again each time: a handle is not authorization. Ticket 22 adds the
//!   other kinds, relations, list tokens and copy provenance.
//! - `⟦f_x⟧` and `⟦src_x⟧` go to `ai::figures`, which reads the stored results.
//! - Anything else renders "Nura can't show that", which tells the model nothing.
//!
//! The page puts each value in a plain text node: never parsed as Markdown, never scanned for tokens.

use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;

use super::rows;
use crate::{
    ai::{
        figures::{self, CANT_SHOW, Chip, Results, Shown},
        handles::{HandleError, HandleMap, Target},
        wire::Prefix,
    },
    app::{App, read},
    error::Result,
};

/// Fields of a person a token may show.
const PERSON_FIELDS: &[&str] = &["first_name", "last_name", "phone", "email", "address"];

/// What a token renders as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Rendered {
    /// A record's value, as plain text.
    Value {
        text: String,
    },
    Figure {
        figure: Shown,
    },
    Source {
        chip: Chip,
    },
    /// The record is in Trash on this device.
    InTrash {
        text: &'static str,
    },
    /// The record isn't on this device.
    Missing {
        text: &'static str,
    },
    /// An unknown handle, kind or field, or a field that is never shown.
    Refused {
        text: &'static str,
    },
}

pub const IN_TRASH: &str = "In Trash";
pub const MISSING: &str = "Not on this device";

fn refused() -> Rendered {
    Rendered::Refused { text: CANT_SHOW }
}

/// Whether a record is in Trash, or gone, on this device.
fn gone(db: &Connection, table: &str, id: &str) -> Result<Rendered> {
    let sql = format!("SELECT deleted_at FROM {} WHERE id = ?1", super::known(table)?);
    let found = rows(db, &sql, [id])?;
    Ok(match found.first() {
        Some(row) if !row["deleted_at"].is_null() => Rendered::InTrash { text: IN_TRASH },
        _ => Rendered::Missing { text: MISSING },
    })
}

/// Renders one token, written as it appears inside the brackets.
pub fn render(db: &Connection, conversation: &str, token: &str) -> Result<Rendered> {
    let mut steps = token.split('.');
    let head = steps.next().unwrap_or_default();
    let field = steps.next();
    let deeper = steps.next().is_some();
    match head.split_once('_').map(|(p, _)| p) {
        Some("f") if field.is_none() || field == Some("live") => {
            let results = Results::of(db, conversation)?;
            return Ok(match figures::figure(db, conversation, head, &results)? {
                Some(figure) => Rendered::Figure { figure },
                None => refused(),
            });
        }
        Some("src") if field.is_none() => {
            return Ok(match figures::source(db, conversation, head)? {
                Some(chip) => Rendered::Source { chip },
                None => refused(),
            });
        }
        Some("p") if !deeper => {}
        _ => return Ok(refused()),
    }
    let column = match field {
        None => "name",
        Some(f) if PERSON_FIELDS.contains(&f) => f,
        Some(_) => return Ok(refused()),
    };
    let map = HandleMap::new(conversation);
    let entry = match map.resolve(db, head, Prefix::Person) {
        Ok(entry) => entry,
        Err(HandleError::Vault(e)) => return Err(e),
        Err(_) => return Ok(refused()),
    };
    let Target::Record(id) = &entry.target else { return Ok(refused()) };
    match map.recheck(db, &entry) {
        Ok(_) => {}
        Err(HandleError::Unavailable) => return gone(db, "customer", id),
        Err(HandleError::Vault(e)) => return Err(e),
        Err(_) => return Ok(refused()),
    }
    let sql = format!("SELECT {column} FROM customer WHERE id = ?1 AND deleted_at IS NULL");
    let found = rows(db, &sql, [id])?;
    Ok(match found.first().map(|r| &r[column]) {
        Some(Value::String(text)) => Rendered::Value { text: text.clone() },
        Some(_) => Rendered::Value { text: String::new() },
        None => gone(db, "customer", id)?,
    })
}

/// Renders one token of a conversation for the chat panel.
#[tauri::command]
pub async fn ai_render_token(shared: App<'_>, conversation: String, token: String) -> Result<Rendered> {
    read(&shared, move |db| render(db, &conversation, &token)).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        ai::handles::Minter,
        records::{Batch, assistant},
        row,
        vault::db::memory,
    };

    fn setup() -> (Connection, String, String) {
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        let who = batch
            .create(
                "customer",
                row! {
                    "first_name" => "Synthetic", "last_name" => "Lopez", "phone" => "555-0142",
                    "email" => "synthetic@example.com", "address" => "1 ⟦p_aaaaaa.phone⟧ Way", "notes" => "Private note",
                },
            )
            .unwrap();
        let talk = assistant::start(&batch, false).unwrap();
        let handle = HandleMap::new(&talk)
            .mint(&batch, Minter::Chip, Prefix::Person, Target::Record(who.clone()))
            .unwrap()
            .to_string();
        batch.commit(None).unwrap();
        (db, talk, handle)
    }

    #[test]
    fn a_person_token_renders_its_name_and_listed_fields() {
        let (db, talk, p) = setup();
        let text = |token: &str| match render(&db, &talk, token).unwrap() {
            Rendered::Value { text } => text,
            other => panic!("{token}: {other:?}"),
        };
        assert_eq!(text(&p), "Synthetic Lopez");
        assert_eq!(text(&format!("{p}.first_name")), "Synthetic");
        assert_eq!(text(&format!("{p}.last_name")), "Lopez");
        assert_eq!(text(&format!("{p}.phone")), "555-0142");
        assert_eq!(text(&format!("{p}.email")), "synthetic@example.com");
        // A value is plain text: a token inside it is just characters.
        assert_eq!(text(&format!("{p}.address")), "1 ⟦p_aaaaaa.phone⟧ Way");
    }

    #[test]
    fn other_fields_kinds_and_handles_render_the_placeholder() {
        let (db, talk, p) = setup();
        let refused = Rendered::Refused { text: CANT_SHOW };
        for token in [
            format!("{p}.notes"),
            format!("{p}.ssn"),
            format!("{p}.policies.policy_number"),
            "p_zzzzzz".into(),
            "p_zzzzzz.phone".into(),
            "pol_zzzzzz".into(),
            "f_zzzzzz".into(),
            "src_zzzzzz".into(),
            "nonsense".into(),
        ] {
            assert_eq!(render(&db, &talk, &token).unwrap(), refused, "{token}");
        }
        // A handle of another conversation is unknown here.
        let mut db = db;
        let batch = Batch::begin(&mut db, "Other").unwrap();
        let other = assistant::start(&batch, false).unwrap();
        batch.commit(None).unwrap();
        assert_eq!(render(&db, &other, &p).unwrap(), refused);
    }

    #[test]
    fn her_number_renders_on_the_device_and_no_request_held_it() {
        use crate::ai::agent::{
            Message, View,
            tests::{Room, scripted},
        };
        let mut db = memory();
        let batch = Batch::begin(&mut db, "Add").unwrap();
        batch
            .create(
                "customer",
                row! { "first_name" => "Synthetic", "last_name" => "Lopez", "phone" => "555-0142" },
            )
            .unwrap();
        batch.commit(None).unwrap();
        let room = Room::new(db);
        let t = scripted(&["phone_answer"]);
        let msg =
            Message { text: "What's Synthetic Lopez's number?".into(), confirm: true, ..Message::default() };
        let (talk, _) = room.ask_with(&t, msg, &|_| {});
        let View { messages, .. } = room.view(&talk);
        let answer = &messages.last().unwrap().blocks;
        let token = answer
            .iter()
            .find_map(|b| match b {
                figures::Block::Paragraph { spans } => spans.iter().find_map(|s| match s {
                    figures::Inline::Token { token, .. } => Some(token.clone()),
                    _ => None,
                }),
                _ => None,
            })
            .expect("the answer keeps the token");
        assert!(token.starts_with("p_") && token.ends_with(".phone"), "{token}");
        let db = room.db.lock().unwrap();
        assert_eq!(render(&db, &talk, &token).unwrap(), Rendered::Value { text: "555-0142".into() });
        // The phone was never in a request, nor is it in what the conversation stores.
        let chats = t.chats();
        assert_eq!(chats.len(), 1);
        for body in &chats {
            let text = body.to_string();
            assert!(!text.contains("0142") && !text.contains("Lopez"), "{text}");
        }
        for row in crate::records::ai_sent::list(&db, false, 10, 0).unwrap() {
            let body = crate::records::ai_sent::body(&db, row.id).unwrap().unwrap_or_default();
            assert!(!body.contains("0142"));
        }
        let stored = assistant::messages(&db, &talk).unwrap();
        assert!(stored.iter().all(|m| !m.parts.to_string().contains("0142")));
    }

    #[test]
    fn a_record_in_trash_says_so_and_shows_no_value() {
        let (db, talk, p) = setup();
        db.execute("UPDATE customer SET deleted_at = 1", []).unwrap();
        assert_eq!(render(&db, &talk, &format!("{p}.phone")).unwrap(), Rendered::InTrash { text: IN_TRASH });
        db.execute("DELETE FROM customer", []).unwrap();
        assert_eq!(render(&db, &talk, &p).unwrap(), Rendered::Missing { text: MISSING });
        assert_eq!(json!(Rendered::Missing { text: MISSING }), json!({ "kind": "missing", "text": MISSING }));
    }
}
