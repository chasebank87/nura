//! The Nura assistant. It is off until the user turns it on, on each device.
//!
//! `egress` names what each vault column may become when it leaves the device. Nothing reads it yet.

pub mod egress;

use rusqlite::Connection;

use crate::{error::Result, records::settings};

/// The setting that turns the assistant on. It stays on this device, so each device opts in on its own.
pub const ENABLED: &str = "ai.enabled";

/// Whether the user turned the assistant on for this device. A missing or unknown value means off.
pub fn enabled(db: &Connection) -> Result<bool> {
    Ok(settings::get(db, ENABLED)?.as_deref() == Some("1"))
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
