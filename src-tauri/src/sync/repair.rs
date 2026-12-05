//! Rules that a merge result can break, and how sync puts them right before the apply commits.
//!
//! Every repair is an ordinary write on this device, stamped by the triggers or by `restamp`, so it goes to
//! the other devices like any edit, and each device that sees the same merged state makes the same repair.

use std::collections::BTreeSet;

use rusqlite::Connection;

use super::{in_batch, notice};
use crate::{
    error::Result,
    records::{self, trash},
};

/// The `change` label of a child that went to Trash with its owner.
pub const WITH_OWNER: &str = "Moved to Trash with its owner";

/// Notice kinds. Settings shows them by kind, with the rows they name.
pub mod kinds {
    /// A live child arrived under an owner in Trash, or its owner went to Trash on another device, so the
    /// child joined the owner's trash batch. `other` is the owner.
    pub const TRASHED_WITH_OWNER: &str = "trashed_with_owner";
}

/// Shows the notice on a device that received a child another device moved to Trash with its owner, so
/// every device tells the user, not only the one that made the move.
pub fn received_with_owner(tx: &Connection, table: &str, id: &str) -> Result<()> {
    if let Some((owner_table, owner)) = trash::owner_of(tx, table, id)? {
        notice(tx, kinds::TRASHED_WITH_OWNER, table, id, Some(&format!("{owner_table}/{owner}")))?;
    }
    Ok(())
}

/// Puts each live record that can't be without a trashed owner into that owner's trash batch, with the
/// owner's `deleted_at`, so restoring the batch on any device brings both back (spec, "Trash and purge",
/// and owner decision 3: the owner isn't restored). `touched` are the record rows the apply changed. Each
/// is checked as a child and, once in Trash, as an owner whose live children follow it.
pub fn adopt(tx: &Connection, touched: &[(String, String)]) -> Result<()> {
    let mut work: Vec<(String, String)> = touched.to_vec();
    let mut seen = BTreeSet::new();
    while let Some((table, id)) = work.pop() {
        if !records::TABLES.contains(&table.as_str()) || !seen.insert((table.clone(), id.clone())) {
            continue;
        }
        if let Some((owner_table, owner, batch, at)) = trash::owner_in_trash(tx, &table, &id)? {
            in_batch(tx, &batch, WITH_OWNER, || {
                records::trash_into(tx, &table, &id, &batch, at, WITH_OWNER)
            })?;
            notice(tx, kinds::TRASHED_WITH_OWNER, &table, &id, Some(&format!("{owner_table}/{owner}")))?;
        }
        if records::image(tx, &table, &id).is_ok_and(|row| !row["deleted_at"].is_null()) {
            work.extend(trash::dependents(tx, &table, &id)?.into_iter().map(|(t, kid)| (t.to_owned(), kid)));
        }
    }
    Ok(())
}
